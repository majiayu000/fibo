//! A client of one machine over a byte pipe: usually a `fibo remote --stdio` child,
//! run here or through `ssh`. Requests are matched to replies by id; a stream's lines
//! go to the callback registered with the request that opened it.
//!
//! Callbacks run on the reader thread: they must not wait on this client (a request
//! from inside one would wait for the thread that is running it). Hand work to a
//! channel instead.
use crate::protocol::{Incoming, Op, Request, StreamBody};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Reply = Result<Value, String>;
type OnStream = Box<dyn FnMut(StreamBody) + Send>;

/// Maximum bytes read for a single newline-delimited protocol reply line (16 MiB, aligned
/// with the mobile client's `MAX_LINE_BYTES` so large snapshots fit while preventing OOM).
const MAX_INCOMING_LINE: usize = 16 * crate::protocol::MAX_LINE;
/// Maximum bytes buffered per child stderr line.
const MAX_STDERR_LINE: usize = 64 * 1024;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

enum BoundedLine {
    Eof,
    Line,
    TooLong,
}

fn read_bounded_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max: usize,
) -> io::Result<BoundedLine> {
    buf.clear();
    let n = reader
        .by_ref()
        .take(max.saturating_add(1) as u64)
        .read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(BoundedLine::Eof);
    }
    if buf.len() > max {
        return Ok(BoundedLine::TooLong);
    }
    if buf.ends_with(b"\n") {
        buf.pop();
        if buf.ends_with(b"\r") {
            buf.pop();
        }
    }
    Ok(BoundedLine::Line)
}

#[derive(Default)]
struct Shared {
    pending: HashMap<u64, Sender<Reply>>,
    streams: HashMap<u64, OnStream>,
    /// Stream ids whose callback is currently running on the reader thread.
    in_flight: HashSet<u64>,
    /// In-flight streams that `close()` asked to drop before their callback returned.
    closed_in_flight: HashSet<u64>,
    /// Why the pipe ended; set once, then every request fails with it.
    ended: Option<String>,
}

pub struct Client {
    writer: Mutex<Box<dyn Write + Send>>,
    next: AtomicU64,
    shared: Arc<Mutex<Shared>>,
    child: Mutex<Option<Child>>,
}

impl Client {
    /// Runs `argv` and speaks the protocol on its stdin and stdout. The last line it
    /// writes to stderr becomes the reason when it ends (ssh's own errors land there).
    pub fn spawn(argv: &[String]) -> io::Result<Self> {
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| io::Error::other("empty command"))?;
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let errors = std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            let mut last = None;
            loop {
                match read_bounded_line(&mut reader, &mut buf, MAX_STDERR_LINE) {
                    Ok(BoundedLine::Eof) | Err(_) => break,
                    Ok(BoundedLine::Line) => {
                        let text = String::from_utf8_lossy(&buf);
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            last = Some(trimmed.to_owned());
                        }
                    }
                    Ok(BoundedLine::TooLong) => {
                        let text = String::from_utf8_lossy(&buf);
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            last = Some(trimmed.to_owned());
                        }
                        loop {
                            let avail = match reader.fill_buf() {
                                Ok([]) | Err(_) => break,
                                Ok(bytes) => bytes,
                            };
                            if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
                                reader.consume(pos + 1);
                                break;
                            }
                            let len = avail.len();
                            reader.consume(len);
                        }
                    }
                }
            }
            last
        });
        let client = Self::start(stdout, stdin, Some(errors));
        *lock(&client.child) = Some(child);
        Ok(client)
    }

    /// Speaks the protocol on an existing pair, e.g. both ends of a test pipe.
    pub fn new(read: impl Read + Send + 'static, write: impl Write + Send + 'static) -> Self {
        Self::start(read, write, None)
    }

    fn start(
        read: impl Read + Send + 'static,
        write: impl Write + Send + 'static,
        stderr: Option<std::thread::JoinHandle<Option<String>>>,
    ) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let reader = Arc::clone(&shared);
        std::thread::spawn(move || {
            let mut reason = bi!("连接断开", "Disconnected").to_owned();
            let mut input = BufReader::new(read);
            let mut line = Vec::new();
            loop {
                match read_bounded_line(&mut input, &mut line, MAX_INCOMING_LINE) {
                    Ok(BoundedLine::Eof) | Err(_) => break,
                    Ok(BoundedLine::TooLong) => {
                        reason = bi!(
                            "对方返回的单行超过上限，连接结束",
                            "Remote reply line exceeded the limit; connection closed"
                        )
                        .to_owned();
                        break;
                    }
                    Ok(BoundedLine::Line) => {}
                }
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                match serde_json::from_slice::<Incoming>(&line) {
                    Ok(Incoming::Reply { id, ok }) => reply(&reader, id, Ok(ok)),
                    Ok(Incoming::Failed { id, error }) => reply(&reader, id, Err(error)),
                    Ok(Incoming::Stream(m)) => {
                        let end = matches!(m.body, StreamBody::End { .. });
                        // Taken out while it runs, so the callback may close streams without
                        // deadlocking; track in_flight so concurrent close() is never lost.
                        let callback = {
                            let mut s = lock(&reader);
                            let cb = s.streams.remove(&m.stream);
                            if cb.is_some() {
                                s.in_flight.insert(m.stream);
                            }
                            cb
                        };
                        if let Some(mut callback) = callback {
                            callback(m.body);
                            let mut s = lock(&reader);
                            s.in_flight.remove(&m.stream);
                            let closed = s.closed_in_flight.remove(&m.stream);
                            if !end && !closed && s.ended.is_none() {
                                s.streams.insert(m.stream, callback);
                            }
                        }
                    }
                    Ok(Incoming::Error { error }) => {
                        reason = error;
                        break;
                    }
                    Err(e) => {
                        reason = bi_fmt!(
                            "对方说的不是远程协议：{e}",
                            "Remote peer did not speak the remote protocol: {e}"
                        );
                        break;
                    }
                }
            }
            // The child is gone once its stdout ends; its stderr says why.
            if let Some(why) = stderr.and_then(|h| h.join().ok().flatten()) {
                reason = why;
            }
            let (pending, streams) = {
                let mut s = lock(&reader);
                s.ended.get_or_insert(reason.clone());
                (
                    std::mem::take(&mut s.pending),
                    std::mem::take(&mut s.streams),
                )
            };
            for (_, tx) in pending {
                let _ = tx.send(Err(reason.clone()));
            }
            for (_, mut callback) in streams {
                callback(StreamBody::End {
                    reason: reason.clone(),
                });
            }
        });
        Self {
            writer: Mutex::new(Box::new(write)),
            next: AtomicU64::new(1),
            shared,
            child: Mutex::new(None),
        }
    }

    /// Sends `op` and waits for its reply.
    pub fn request(&self, op: Op, timeout: Duration) -> io::Result<Value> {
        self.call(op, None, timeout).map(|(_, ok)| ok)
    }

    /// Opens a stream (`events` or `watch`): `on` gets each of its lines, the last one
    /// an `End`. Returns the stream's id and the reply that opened it.
    pub fn stream(
        &self,
        op: Op,
        on: impl FnMut(StreamBody) + Send + 'static,
        timeout: Duration,
    ) -> io::Result<(u64, Value)> {
        self.call(op, Some(Box::new(on)), timeout)
    }

    /// Ends a stream; its callback is dropped without an `End`.
    pub fn close(&self, stream: u64) {
        {
            let mut s = lock(&self.shared);
            s.streams.remove(&stream);
            if s.in_flight.contains(&stream) {
                s.closed_in_flight.insert(stream);
            }
        }
        let _ = self.send(Request {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            op: Op::Close { stream },
        });
    }

    /// Why the pipe ended, once it has.
    pub fn ended(&self) -> Option<String> {
        lock(&self.shared).ended.clone()
    }

    fn call(&self, op: Op, on: Option<OnStream>, timeout: Duration) -> io::Result<(u64, Value)> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        {
            let mut s = lock(&self.shared);
            if let Some(why) = &s.ended {
                return Err(io::Error::other(why.clone()));
            }
            s.pending.insert(id, tx);
            if let Some(on) = on {
                s.streams.insert(id, on);
            }
        }
        let forget = |s: &Mutex<Shared>| {
            let mut s = lock(s);
            s.pending.remove(&id);
            s.streams.remove(&id);
        };
        if let Err(e) = self.send(Request { id, op }) {
            forget(&self.shared);
            return Err(e);
        }
        match rx.recv_timeout(timeout) {
            Ok(Ok(ok)) => Ok((id, ok)),
            Ok(Err(error)) => {
                forget(&self.shared);
                Err(io::Error::other(error))
            }
            Err(_) => {
                forget(&self.shared);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    bi!("对方没有回复", "Remote peer did not reply"),
                ))
            }
        }
    }

    fn send(&self, request: Request) -> io::Result<()> {
        let mut line = serde_json::to_vec(&request).map_err(io::Error::other)?;
        line.push(b'\n');
        let mut w = lock(&self.writer);
        w.write_all(&line)?;
        w.flush()
    }
}

fn reply(shared: &Mutex<Shared>, id: u64, result: Reply) {
    if let Some(tx) = lock(shared).pending.remove(&id) {
        let _ = tx.send(result);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(mut child) = lock(&self.child).take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    /// A fake machine on the other end of a loopback connection, which every platform has:
    /// answers each request with `answer(request)`, a list of lines to write back.
    fn machine(answer: impl Fn(&Value) -> Vec<Value> + Send + 'static) -> Client {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (theirs, _) = listener.accept().unwrap();
        let mut out = theirs.try_clone().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(theirs).lines().map_while(Result::ok) {
                let request: Value = serde_json::from_str(&line).unwrap();
                for reply in answer(&request) {
                    writeln!(out, "{reply}").unwrap();
                }
            }
        });
        Client::new(ours.try_clone().unwrap(), ours)
    }

    #[test]
    fn replies_reach_the_request_that_asked() {
        let c = machine(|r| vec![json!({ "id": r["id"], "ok": { "op": r["op"] } })]);
        let t = Duration::from_secs(5);
        assert_eq!(c.request(Op::List, t).unwrap(), json!({ "op": "list" }));
        let err = machine(|r| vec![json!({ "id": r["id"], "error": "不认识" })])
            .request(Op::List, t)
            .unwrap_err();
        assert_eq!(err.to_string(), "不认识");
    }

    #[test]
    fn a_stream_gets_its_lines_and_the_end_when_the_pipe_closes() {
        let c = machine(|r| {
            let id = r["id"].clone();
            if r["op"] == "watch" {
                vec![
                    json!({ "id": id, "ok": { "stream": id, "cols": 80, "rows": 24 } }),
                    json!({ "stream": id, "type": "output", "vt": "aGk=" }),
                ]
            } else {
                vec![]
            }
        });
        let (tx, rx) = channel();
        let (stream, ok) = c
            .stream(
                Op::Watch {
                    terminal: "t".into(),
                    take: false,
                },
                move |body| tx.send(body).unwrap(),
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(ok["cols"], 80);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            StreamBody::Output { vt: "aGk=".into() }
        );
        assert!(stream > 0);
        drop(c);
    }

    #[test]
    fn a_dead_child_fails_waiting_requests_with_its_last_error() {
        #[cfg(unix)]
        let argv = [
            "sh".to_owned(),
            "-c".to_owned(),
            "read line; echo 'ssh: connect to host mac2: Connection refused' >&2".to_owned(),
        ];
        #[cfg(windows)]
        let argv = [
            "cmd".to_owned(),
            "/c".to_owned(),
            "echo ssh: connect to host mac2: Connection refused 1>&2".to_owned(),
        ];
        let c = Client::spawn(&argv).unwrap();
        let err = c.request(Op::List, Duration::from_secs(5)).unwrap_err();
        assert!(err.to_string().contains("Connection refused"), "{err}");
        assert!(c.ended().unwrap().contains("Connection refused"));
        assert!(c.request(Op::List, Duration::from_secs(5)).is_err());
    }

    #[test]
    fn a_silent_machine_times_out() {
        let c = machine(|_| vec![]);
        let err = c.request(Op::List, Duration::from_millis(100)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn closing_a_stream_while_its_callback_runs_does_not_resurrect_it() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_cb = Arc::clone(&calls);

        let c = machine(|r| {
            let id = r["id"].clone();
            if r["op"] == "watch" {
                vec![
                    json!({ "id": id, "ok": { "stream": id, "cols": 80, "rows": 24 } }),
                    json!({ "stream": id, "type": "output", "vt": "MQ==" }),
                    json!({ "stream": id, "type": "output", "vt": "Mg==" }),
                ]
            } else {
                vec![]
            }
        });
        let (stream, _) = c
            .stream(
                Op::Watch {
                    terminal: "t".into(),
                    take: false,
                },
                move |_| {
                    let n = calls_cb.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        let _ = entered_tx.send(());
                        let _ = release_rx.recv_timeout(Duration::from_secs(5));
                    }
                },
                Duration::from_secs(5),
            )
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // Close while the first callback invocation is still in flight.
        c.close(stream);
        release_tx.send(()).unwrap();
        // Send a subsequent request to act as a barrier on the reader thread.
        let _ = c.request(Op::Ping, Duration::from_millis(50));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "closed stream callback must not be re-inserted and receive later events"
        );
    }

    #[test]
    fn read_bounded_line_enforces_exact_cap_and_handles_crlf() {
        let mut r = BufReader::new(&b"abcd\r\n123456\n"[..]);
        let mut buf = Vec::new();
        assert!(matches!(
            read_bounded_line(&mut r, &mut buf, 6).unwrap(),
            BoundedLine::Line
        ));
        assert_eq!(buf, b"abcd");
        assert!(matches!(
            read_bounded_line(&mut r, &mut buf, 6).unwrap(),
            BoundedLine::TooLong
        ));
    }

    #[test]
    fn oversized_incoming_line_without_newline_ends_client_without_oom() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut theirs, _) = listener.accept().unwrap();
        let (done_tx, done_rx) = channel();
        let writer_thread = std::thread::spawn(move || {
            let chunk = vec![b'x'; 64 * 1024];
            let mut sent = 0;
            while sent <= MAX_INCOMING_LINE + chunk.len() {
                if theirs.write_all(&chunk).is_err() {
                    break;
                }
                sent += chunk.len();
            }
            // Keep the peer socket open until the client observes the line limit so unread
            // request bytes on `theirs` do not trigger a premature TCP RST.
            let _ = done_rx.recv_timeout(Duration::from_secs(5));
        });
        let c = Client::new(ours.try_clone().unwrap(), ours);
        let err = c.request(Op::List, Duration::from_secs(5)).unwrap_err();
        let _ = done_tx.send(());
        assert!(
            err.to_string().contains("超过上限"),
            "unexpected error: {err}"
        );
        assert!(c.ended().unwrap().contains("超过上限"));
        let _ = writer_thread.join();
    }

    #[test]
    fn poisoned_locks_do_not_panic_on_drop_or_subsequent_calls() {
        let c = machine(|r| vec![json!({ "id": r["id"], "ok": {} })]);
        let shared = Arc::clone(&c.shared);
        let _ = std::thread::spawn(move || {
            let _g = shared.lock().unwrap();
            panic!("intentional poison");
        })
        .join();
        assert!(c.shared.is_poisoned());
        assert!(c.ended().is_none());
        c.close(999);
        drop(c);
    }
}
