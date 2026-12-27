use fibo_core::outbox::{Outbox, Refused};
use fibo_core::{protocol::*, terminal::Vt};
use fibo_platform::local;
use futures::channel::mpsc::UnboundedSender;
use std::io;
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
/// Input waiting for the host beyond this is refused: no hand types it, a runaway does.
const OUTBOX_LIMIT: usize = 1 << 20;

mod claim;

/// v0.1.10 lists every request it understands in these two refusals. Leave
/// other errors (including malformed arguments to a known request) intact.
pub(crate) fn remote_terminal_refusal(reason: &mut String) {
    if reason.starts_with("unsupported or invalid request: unknown variant `OpenTerminal`")
        || reason.starts_with("unsupported or invalid request: unknown variant `WatchPane`")
    {
        *reason = t!("请先在那台电脑上更新 Fibo，再打开远程终端").into();
    }
}

pub struct State {
    /// Only this stream's explicit claim may release these keys.
    pub(crate) claim: Option<Vec<u8>>,
    pub vt: Option<Vt>,
    /// The host that attached this terminal, for uploads over a separate stream.
    pub instance: Option<String>,
    pub writable: bool,
    pub error: Option<String>,
    pub request_error: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub socket: Option<local::Stream>,
    pub ended: bool,
    /// The link failed and may come back, including before the first screen arrives.
    pub dropped: bool,
    /// The scheme `vt` was last repainted with; a fresh screen from the host has none.
    pub scheme: Option<fibo_core::terminal::TermColors>,
    /// The cursor shape `vt` was last given; a fresh screen from the host has none.
    pub cursor_shape: Option<crate::ui::terminal_text::CursorDefault>,
}
/// OpenTerminal already exchanged Hello and the launch receipt. Attached is next.
pub(crate) type Launched = (local::Stream, String);

pub struct Connection {
    /// A passive connection through an SSH forward never inherits input.
    pub watch: bool,
    pub state: Arc<Mutex<State>>,
    pub dirty: Arc<AtomicBool>,
    /// BELs the program rang since this pane connected; counted by the display copy.
    pub bells: Arc<AtomicU64>,
    /// Latest OSC 52 clipboard write from the program; the UI thread applies it.
    /// Separate from `state`: the callback runs while the reader holds that lock.
    pub clipboard: Arc<Mutex<Option<String>>>,
    outbox: Arc<Outbox>,
    /// Set under `state`'s lock when the pane lets go, as `RecognitionConnection` does: a
    /// thread still connecting then never attaches for it.
    closed: Arc<AtomicBool>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.outbox.abandon();
        // The lock the connecting thread stores its socket under: either it sees `closed`
        // and leaves, or its socket is here to shut.
        let state = self.state.lock();
        self.closed.store(true, Ordering::Release);
        if let Ok(s) = &state
            && let Some(socket) = &s.socket
        {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }
}
impl Connection {
    #[cfg(all(test, feature = "visual-test"))]
    pub(crate) fn finish_unstarted(&self) -> Vec<Request> {
        self.outbox.close();
        self.outbox.take().unwrap_or_default()
    }

    /// Still connecting, with no screen yet, and nothing started to bring one: `new` starts
    /// the thread that does. The window's tests keep it so, since that thread, waking the
    /// pane once it fails, wakes their scheduler from outside it (#613).
    pub(crate) fn unstarted(watch: bool) -> Self {
        Self {
            watch,
            state: Arc::new(Mutex::new(State {
                claim: None,
                vt: None,
                instance: None,
                writable: false,
                error: None,
                request_error: None,
                cols: 80,
                rows: 24,
                socket: None,
                ended: false,
                dropped: false,
                scheme: None,
                cursor_shape: None,
            })),
            dirty: Arc::new(AtomicBool::new(false)),
            bells: Arc::new(AtomicU64::new(0)),
            clipboard: Arc::new(Mutex::new(None)),
            outbox: Arc::new(Outbox::new(OUTBOX_LIMIT)),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn new(socket: &Path, id: &str, takeover: bool, wake: UnboundedSender<()>) -> Self {
        Self::on_stream(socket, id, takeover, wake, None)
    }

    pub(crate) fn on_stream(
        socket: &Path,
        id: &str,
        takeover: bool,
        wake: UnboundedSender<()>,
        launched: Option<Launched>,
    ) -> Self {
        let elsewhere = crate::attach::Host::of(socket).attached();
        let watch = !takeover && elsewhere;
        let result = Self::unstarted(watch);
        let state = Arc::clone(&result.state);
        let dirty = Arc::clone(&result.dirty);
        let bells = Arc::clone(&result.bells);
        let clipboard = Arc::clone(&result.clipboard);
        let receiver = Arc::clone(&result.outbox);
        let unsent = Arc::clone(&result.outbox);
        let closed = Arc::clone(&result.closed);
        let socket = socket.to_owned();
        let id = id.to_owned();
        std::thread::spawn(move || {
            let work = (|| -> io::Result<()> {
                let (mut stream, greeted) = match launched {
                    Some((stream, instance)) => (stream, Some(instance)),
                    None => (local::Stream::connect(socket)?, None),
                };
                stream.set_write_timeout(Some(std::time::Duration::from_secs(5)))?;
                {
                    let mut slot = crate::sync::lock(&state);
                    // Its pane went before there was a socket to shut: attaching now, with
                    // takeover, would take the terminal's input from the pane on screen.
                    if closed.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    slot.socket = Some(stream.try_clone()?);
                }
                if greeted.is_none() {
                    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR })?;
                    let open = if watch {
                        Request::WatchPane {
                            id,
                            clipboard: elsewhere,
                        }
                    } else {
                        Request::Attach {
                            id,
                            takeover,
                            watch,
                            clipboard: elsewhere,
                        }
                    };
                    send(&mut stream, CONTROL, &open)?;
                } // OpenTerminal already subscribed to its own screen.
                let instance = if let Some(instance) = greeted {
                    instance
                } else {
                    match receive::<Reply>(&mut stream)? {
                        Reply::Hello {
                            major: MAJOR,
                            instance,
                            ..
                        } => instance,
                        r => return Err(io::Error::other(format!("handshake: {r:?}"))),
                    }
                };
                match receive::<Reply>(&mut stream)? {
                    Reply::Attached {
                        writable,
                        cols,
                        rows,
                    } => {
                        let mut state = crate::sync::lock(&state);
                        state.instance = Some(instance);
                        state.writable = writable && !watch;
                        state.cols = cols;
                        state.rows = rows;
                    }
                    Reply::Error(mut reason) => {
                        if watch {
                            remote_terminal_refusal(&mut reason);
                        }
                        // The host answered the attach. Repeating it cannot restore this terminal.
                        unsent.abandon();
                        let mut state = crate::sync::lock(&state);
                        state.claim = None;
                        state.error = Some(fibo_core::i18n::say(&reason).into());
                        state.socket = None;
                        let _ = wake.unbounded_send(());
                        return Ok(());
                    }
                    r => return Err(io::Error::other(format!("attach: {r:?}"))),
                }
                let mut writer = stream.try_clone()?;
                let write_state = Arc::clone(&state);
                let write_wake = wake.clone();
                std::thread::spawn(move || {
                    // Whatever queued while the last batch was on its way goes together.
                    'batches: while let Some(batch) = receiver.take() {
                        for request in batch {
                            let sent = match &request {
                                Request::Input { bytes, lossy } => {
                                    send_input(&mut writer, bytes, *lossy)
                                }
                                _ => send(&mut writer, CONTROL, &request),
                            };
                            if let Err(error) = sent {
                                receiver.abandon();
                                let mut state = crate::sync::lock(&write_state);
                                state.error =
                                    Some(t!("{error}；输入结果未知，请勿自动重发", error));
                                state.claim = None;
                                state.writable = false;
                                let _ = write_wake.unbounded_send(());
                                let _ = writer.shutdown(std::net::Shutdown::Both);
                                break 'batches;
                            }
                        }
                    }
                });
                let mut snapshot = Vec::new();
                loop {
                    let (kind, bytes) = read_frame(&mut stream)?;
                    let mut state = crate::sync::lock(&state);
                    match kind {
                        SNAPSHOT => {
                            if snapshot.len() + bytes.len() > 64 * 1024 * 1024 {
                                return Err(io::Error::other("snapshot exceeds memory limit"));
                            }
                            snapshot.extend(bytes);
                            continue;
                        }
                        READY => {
                            // A resync replaced a backlog which may have included
                            // both grant and revocation. Never retry its keys.
                            if state.vt.is_some() {
                                state.cancel_claim();
                            }
                            let mut vt = Vt::restore(&snapshot)?;
                            let rung = Arc::clone(&bells);
                            vt.on_bell(move || {
                                rung.fetch_add(1, Ordering::Relaxed);
                            })?;
                            let slot = Arc::clone(&clipboard);
                            vt.on_clipboard_text(move |text| {
                                if let Ok(mut slot) = slot.lock() {
                                    *slot = Some(text);
                                }
                            })?;
                            state.vt = Some(vt);
                            state.scheme = None;
                            state.cursor_shape = None;
                            snapshot.clear();
                            snapshot.shrink_to_fit();
                        }
                        OUTPUT => {
                            state
                                .vt
                                .as_mut()
                                .ok_or_else(|| io::Error::other("output before snapshot"))?
                                .feed(&bytes);
                        }
                        RESIZED => {
                            let (cols, rows) =
                                serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                            state
                                .vt
                                .as_mut()
                                .ok_or_else(|| io::Error::other("resize before snapshot"))?
                                .resize(cols, rows)?;
                            state.cols = cols;
                            state.rows = rows;
                        }
                        STATUS => {
                            let session: fibo_core::model::Terminal =
                                serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                            if session.state != fibo_core::model::ProcessState::Running {
                                state.claim = None;
                                state.writable = false;
                                state.ended = true;
                            }
                        }
                        WRITABLE => {
                            let granted =
                                serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                            let expected = !watch || state.writable || state.claim.is_some();
                            state.set_writable(granted && expected);
                        }
                        ACK => {
                            match serde_json::from_slice::<Reply>(&bytes)
                                .map_err(io::Error::other)?
                            {
                                Reply::Ok => continue,
                                // A single request can fail while the host still grants input.
                                // Only attach, WRITABLE, process exit and link failure can set it.
                                Reply::Error(error) => {
                                    state.claim = None;
                                    state.request_error = Some(error);
                                }
                                _ => (),
                            }
                        }
                        // A program on that machine copied: taken like its OSC 52.
                        CLIPBOARD => {
                            if let Ok(mut slot) = clipboard.lock() {
                                *slot = Some(String::from_utf8_lossy(&bytes).into_owned());
                            }
                        }
                        _ => return Err(io::Error::other("unknown terminal frame")),
                    }
                    // A pane that has not painted since READY is already dirty.
                    // A grant must still wake it to release the pending keys.
                    let granted = kind == WRITABLE && state.writable && state.claim.is_some();
                    drop(state);
                    if !dirty.swap(true, Ordering::AcqRel) || granted {
                        let _ = wake.unbounded_send(());
                    }
                }
            })();
            if let Err(error) = work {
                unsent.abandon();
                let mut state = crate::sync::lock(&state);
                state.error = Some(t!("连接已断开：{error}", error));
                state.dropped = !state.ended;
                state.claim = None;
                state.writable = false;
                if let Some(socket) = &state.socket {
                    let _ = socket.shutdown(std::net::Shutdown::Both);
                }
                let _ = wake.unbounded_send(());
            }
        });
        result
    }
    pub fn send(&self, request: Request) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "terminal lock poisoned")?;
        if state.ended {
            return Err(t!("进程已退出，这次的输入没发").into());
        }
        if state.dropped {
            return Err(t!("连接已断开，正在重连；这次的输入没发").into());
        }
        // A failed attach or link write explains why taking input is unavailable.
        if let Some(error) = state.error.as_ref().filter(|_| !state.writable) {
            return Err(t!("{error}；这次的输入没发", error));
        }
        if state.vt.is_none() {
            return Err(t!("正在恢复终端，这次的输入没发").into());
        }
        if !state.writable {
            return Err(t!("当前为只读，请先点击「接管输入」；这次的输入没发").into());
        }
        let typed = matches!(&request, Request::Input { lossy: false, .. });
        self.outbox.push(request).map_err(|refused| -> String {
            match refused {
                Refused::Full => t!("还有 1 MiB 输入没送到终端，这次的没发；未自动重试").into(),
                Refused::Closed => t!("连接已断开，这次的输入没发；未自动重试").into(),
            }
        })?;
        if typed {
            state.request_error = None;
        }
        Ok(())
    }
}

/// What the status subscription reports: the host's status, or that the link to the host
/// dropped. A host can itself say recognition is Interrupted (a log folder it could not
/// read); only `Lost` means the window cannot reach the host.
#[derive(Debug, Clone, PartialEq)]
pub enum StatusLink {
    Status {
        instance: String,
        status: Box<RecognitionStatus>,
    },
    Lost(String),
}
impl StatusLink {
    /// For a reader that only wants a phase: a lost link reads as Interrupted.
    pub fn into_status(self) -> RecognitionStatus {
        match self {
            Self::Status { status, .. } => *status,
            Self::Lost(detail) => RecognitionStatus {
                phase: RecognitionPhase::Interrupted,
                detail,
                ..RecognitionStatus::default()
            },
        }
    }
}

/// One blocking status subscription, independent of terminal output. No refresh timer.
pub struct RecognitionConnection {
    socket: Arc<Mutex<Option<local::Stream>>>,
    closed: Arc<AtomicBool>,
}
impl RecognitionConnection {
    pub fn new(path: &Path, wake: UnboundedSender<StatusLink>) -> Self {
        let socket = Arc::new(Mutex::new(None));
        let closed = Arc::new(AtomicBool::new(false));
        let result = Self {
            socket: Arc::clone(&socket),
            closed: Arc::clone(&closed),
        };
        let path = path.to_owned();
        std::thread::spawn(move || {
            // The host can be replaced (a newer build takes over) or restart; keep
            // subscribing so one dropped connection does not freeze the status for good.
            let mut delay = std::time::Duration::from_millis(250);
            let mut reported = false;
            loop {
                let mut subscribed = false;
                let work = (|| -> io::Result<()> {
                    let mut stream = local::Stream::connect(&path)?;
                    {
                        let mut slot = crate::sync::lock(&socket);
                        if closed.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        *slot = Some(stream.try_clone()?);
                    }
                    stream.set_write_timeout(Some(std::time::Duration::from_secs(5)))?;
                    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR })?;
                    send(&mut stream, CONTROL, &Request::WatchRecognition)?;
                    let Reply::Hello {
                        major: MAJOR,
                        instance,
                        ..
                    } = receive::<Reply>(&mut stream)?
                    else {
                        return Err(io::Error::other(t!("识别状态协议不匹配")));
                    };
                    loop {
                        match receive::<Reply>(&mut stream)? {
                            Reply::Recognition(status) => {
                                subscribed = true;
                                if wake
                                    .unbounded_send(StatusLink::Status {
                                        instance: instance.clone(),
                                        status: Box::new(status),
                                    })
                                    .is_err()
                                {
                                    return Ok(());
                                }
                            }
                            _ => return Err(io::Error::other(t!("识别状态响应无效"))),
                        }
                    }
                })();
                if closed.load(Ordering::Acquire) || wake.is_closed() {
                    return;
                }
                let error = match work {
                    Ok(()) => return,
                    Err(error) => error,
                };
                if subscribed {
                    reported = false;
                    delay = std::time::Duration::from_millis(250);
                }
                if !reported {
                    reported = true;
                    let lost = StatusLink::Lost(t!("识别状态连接中断：{error}", error));
                    if wake.unbounded_send(lost).is_err() {
                        return;
                    }
                }
                std::thread::sleep(delay);
                delay = (delay * 2).min(std::time::Duration::from_secs(5));
            }
        });
        result
    }
}
impl Drop for RecognitionConnection {
    fn drop(&mut self) {
        let socket = crate::sync::lock(&self.socket);
        self.closed.store(true, Ordering::Release);
        if let Some(socket) = &*socket {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn input_refusals_describe_the_state_and_never_replay_after_promotion() {
        let connection = Connection::unstarted(false);
        let input = || Request::Input {
            bytes: b"blocked".to_vec(),
            lossy: false,
        };
        assert_eq!(
            connection.send(input()).unwrap_err(),
            t!("正在恢复终端，这次的输入没发")
        );
        connection.state.lock().unwrap().vt = Some(Vt::new(80, 24).unwrap());
        assert_eq!(
            connection.send(input()).unwrap_err(),
            t!("当前为只读，请先点击「接管输入」；这次的输入没发")
        );
        connection.state.lock().unwrap().error = Some("backlog".into());
        assert_eq!(
            connection.send(input()).unwrap_err(),
            t!("{error}；这次的输入没发", error = "backlog")
        );
        connection.state.lock().unwrap().error = None;
        connection.state.lock().unwrap().dropped = true;
        assert_eq!(
            connection.send(input()).unwrap_err(),
            t!("连接已断开，正在重连；这次的输入没发")
        );
        connection.state.lock().unwrap().ended = true;
        assert_eq!(
            connection.send(input()).unwrap_err(),
            t!("进程已退出，这次的输入没发")
        );
        {
            let mut state = connection.state.lock().unwrap();
            state.ended = false;
            state.dropped = false;
            state.writable = true;
        }
        connection
            .send(Request::Input {
                bytes: b"after-promotion".to_vec(),
                lossy: false,
            })
            .unwrap();
        let sent = connection.outbox.take().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(matches!(&sent[0], Request::Input { bytes, .. } if bytes == b"after-promotion"));
    }

    #[test]
    fn a_first_connection_failure_wakes_the_pane_for_retry() {
        let path = std::env::temp_dir().join(format!("fibo-absent-{}.sock", std::process::id()));
        let (tx, mut wake) = futures::channel::mpsc::unbounded();
        let connection = Connection::new(&path, "missing", false, tx);
        futures::executor::block_on(wake.next()).unwrap();
        let state = connection.state.lock().unwrap();
        assert!(state.vt.is_none());
        assert!(state.error.is_some());
        assert!(
            state.dropped,
            "the pane must retry even before its first snapshot"
        );
        assert!(!state.writable);
    }
    #[test]
    fn an_attach_refusal_reports_the_reason_and_does_not_retry() {
        let path = std::env::temp_dir().join(format!("fibo-attach-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = local::Listener::bind(&path).unwrap();
        let host = std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap();
            assert!(matches!(
                receive::<Request>(&mut stream).unwrap(),
                Request::Hello { major: MAJOR }
            ));
            send(
                &mut stream,
                CONTROL,
                &Reply::Hello {
                    major: MAJOR,
                    instance: "test".into(),
                    build: Build::default(),
                },
            )
            .unwrap();
            assert!(matches!(
                receive::<Request>(&mut stream).unwrap(),
                Request::Attach { id, .. } if id == "exited"
            ));
            send(&mut stream, CONTROL, &Reply::Error("shell exited".into())).unwrap();
        });
        let (tx, mut wake) = futures::channel::mpsc::unbounded();
        let connection = Connection::new(&path, "exited", false, tx);
        futures::executor::block_on(wake.next()).unwrap();
        host.join().unwrap();
        std::fs::remove_file(&path).unwrap();
        let state = connection.state.lock().unwrap();
        assert!(!state.dropped, "the host answered, so retrying cannot help");
        assert_eq!(state.error.as_deref(), Some("shell exited"));
        assert!(state.vt.is_none());
        assert!(!state.writable);
    }

    #[test]
    fn a_rejected_terminal_request_wakes_the_pane_without_removing_input() {
        let path = std::env::temp_dir().join(format!("fibo-ack-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = local::Listener::bind(&path).unwrap();
        let peer = std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            assert!(matches!(
                receive(&mut stream).unwrap(),
                Request::Hello { .. }
            ));
            send(
                &mut stream,
                CONTROL,
                &Reply::Hello {
                    major: MAJOR,
                    instance: "test".into(),
                    build: Build::default(),
                },
            )
            .unwrap();
            assert!(matches!(
                receive(&mut stream).unwrap(),
                Request::Attach { .. }
            ));
            send(
                &mut stream,
                CONTROL,
                &Reply::Attached {
                    writable: true,
                    cols: 80,
                    rows: 24,
                },
            )
            .unwrap();
            let snapshot = Vt::new(80, 24).unwrap().snapshot().unwrap();
            write_frame(&mut stream, SNAPSHOT, &snapshot).unwrap();
            write_frame(&mut stream, READY, &[]).unwrap();
            assert!(matches!(receive(&mut stream).unwrap(), Request::Workspace));
            send(&mut stream, ACK, &Reply::Error("refused".into())).unwrap();
            assert!(matches!(
                receive(&mut stream).unwrap(),
                Request::Input { bytes, lossy: false } if bytes == b"kept"
            ));
            send(&mut stream, WRITABLE, &false).unwrap();
            let _ = read_frame(&mut stream);
        });
        let (tx, mut wake) = futures::channel::mpsc::unbounded();
        let connection = Connection::new(&path, "terminal", false, tx);
        futures::executor::block_on(wake.next()).unwrap();
        connection.dirty.store(false, Ordering::Release);
        connection.send(Request::Workspace).unwrap();
        futures::executor::block_on(wake.next()).unwrap();
        {
            let state = connection.state.lock().unwrap();
            assert_eq!(state.instance.as_deref(), Some("test"));
            assert_eq!(state.request_error.as_deref(), Some("refused"));
            assert!(state.writable);
            assert!(!state.dropped);
        }
        connection.dirty.store(false, Ordering::Release);
        connection
            .send(Request::Input {
                bytes: b"kept".to_vec(),
                lossy: false,
            })
            .unwrap();
        futures::executor::block_on(wake.next()).unwrap();
        let state = connection.state.lock().unwrap();
        assert!(state.request_error.is_none());
        assert!(!state.writable, "the owner still changes it using WRITABLE");
        drop(state);
        drop(connection);
        peer.join().unwrap();
        let _ = std::fs::remove_file(path);
    }

    /// A pane can go before its connection reached the host (a tab shown for one frame).
    /// What it started must not attach afterwards, with takeover, for no one. Whether the
    /// pane goes before or after the socket is stored is a race, so it is run many times.
    #[test]
    fn a_connection_dropped_before_it_reaches_the_host_does_not_stay_attached() {
        let path = std::env::temp_dir().join(format!("fibo-gone-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = local::Listener::bind(&path).unwrap();
        for round in 0..20 {
            let (tx, _wake) = futures::channel::mpsc::unbounded();
            drop(Connection::new(&path, "terminal", true, tx));
            let mut stream = listener.accept().unwrap();
            // The host as it is: it answers whatever comes until the line closes. macOS
            // refuses the timeout itself on a line the other end already closed.
            let ended = (|| -> io::Result<()> {
                stream.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
                let _: Request = receive(&mut stream)?;
                let hello = Reply::Hello {
                    major: MAJOR,
                    instance: "test".into(),
                    build: Build::default(),
                };
                send(&mut stream, CONTROL, &hello)?;
                let _: Request = receive(&mut stream)?;
                let attached = Reply::Attached {
                    writable: true,
                    cols: 80,
                    rows: 24,
                };
                send(&mut stream, CONTROL, &attached)?;
                loop {
                    read_frame(&mut stream)?;
                }
            })();
            let error = ended.unwrap_err();
            assert!(
                !matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ),
                "round {round}: still attached after its pane went: {error}"
            );
        }
        let _ = std::fs::remove_file(&path);
    }

    /// Plays one host lifetime: greets a single subscriber, reports `phase`, then exits.
    fn host_once(
        path: &Path,
        instance: &str,
        phase: RecognitionPhase,
    ) -> std::thread::JoinHandle<()> {
        let _ = std::fs::remove_file(path);
        let listener = local::Listener::bind(path).unwrap();
        let instance = instance.to_owned();
        std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap();
            let _: Request = receive(&mut stream).unwrap();
            let hello = Reply::Hello {
                major: MAJOR,
                instance,
                build: Build::default(),
            };
            send(&mut stream, CONTROL, &hello).unwrap();
            let _: Request = receive(&mut stream).unwrap();
            let status = RecognitionStatus {
                phase,
                ..RecognitionStatus::default()
            };
            send(&mut stream, CONTROL, &Reply::Recognition(status)).unwrap();
        })
    }

    #[test]
    fn recognition_resubscribes_after_the_host_is_replaced() {
        let dir = std::env::temp_dir().join(format!("kl-recog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("host.sock");
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let first = host_once(&path, "before", RecognitionPhase::Starting);
        let _connection = RecognitionConnection::new(&path, tx);
        let mut next = || futures::executor::block_on(rx.next()).unwrap();
        let received = |link: StatusLink| match link {
            StatusLink::Status { instance, status } => (instance, status.phase),
            StatusLink::Lost(detail) => panic!("lost: {detail}"),
        };
        assert_eq!(
            received(next()),
            ("before".into(), RecognitionPhase::Starting)
        );
        first.join().unwrap();
        assert!(matches!(next(), StatusLink::Lost(_)));
        host_once(&path, "after", RecognitionPhase::Healthy)
            .join()
            .unwrap();
        assert_eq!(
            received(next()),
            ("after".into(), RecognitionPhase::Healthy)
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
