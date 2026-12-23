//! 「让它修」 when the answer is lost: against a stub host on a socket of its own, which
//! notes each message it gets and answers as told.
use super::*;
use crate::workbench::tests::bench;
use fibo_core::protocol::{CONTROL, MAJOR, receive, send};
use fibo_platform::local::Listener;
use gpui::{TestAppContext, VisualTestContext};
use std::sync::Mutex;

enum Answer {
    HangUp,
    Ok,
    Refuse(&'static str),
}

type Got = Arc<Mutex<Vec<(RequestId, String)>>>;

struct Stub {
    socket: PathBuf,
    /// The request id and turn of each message, in order.
    got: Got,
}

impl Stub {
    fn new(instance: &'static str, answers: Vec<Answer>) -> Self {
        let dir = std::env::temp_dir().join(format!("fibo-cf-{}", id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let listener = Listener::bind(&socket).unwrap();
        let got = Got::default();
        let notes = got.clone();
        std::thread::spawn(move || {
            for answer in answers {
                let mut stream = listener.accept().unwrap();
                receive::<Request>(&mut stream).unwrap();
                let hello = Reply::Hello {
                    major: MAJOR,
                    instance: instance.into(),
                    build: Default::default(),
                };
                send(&mut stream, CONTROL, &hello).unwrap();
                // A client pinned to another instance leaves here, having sent nothing.
                let Ok(Request::Once { request, inner }) = receive(&mut stream) else {
                    continue;
                };
                let Request::ControlAgent { target, .. } = *inner else {
                    panic!("{inner:?}");
                };
                notes.lock().unwrap().push((request, target.turn));
                let reply = match answer {
                    Answer::HangUp => continue,
                    Answer::Ok => Reply::Ok,
                    Answer::Refuse(why) => Reply::Error(why.into()),
                };
                send(&mut stream, CONTROL, &reply).unwrap();
            }
            let _ = std::fs::remove_dir_all(dir);
        });
        Self { socket, got }
    }
    fn offer(&self, turn: &str) -> Offer {
        Offer {
            socket: self.socket.clone(),
            instance: "host".into(),
            terminal: "pty".into(),
            target: ControlTarget {
                session: "s".into(),
                turn: turn.into(),
            },
            queued: false,
            to: "s".into(),
            pr: Arc::new(super::tests::failing("")),
            text: "fix it".into(),
        }
    }
    fn got(&self) -> Vec<(RequestId, String)> {
        self.got.lock().unwrap().clone()
    }
}

/// What a click on 让它修… and then on the preview's button does.
fn ask(w: &Entity<Workbench>, offer: Offer, cx: &mut VisualTestContext) {
    w.update(cx, |w, cx| {
        w.preview_ci_fix(offer, cx);
        w.send_ci_fix(cx);
    });
}

#[gpui::test]
fn reopened_after_a_lost_reply_it_only_repeats_the_same_request(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let (w, host) = (
        bench(cx, "w", Workspace::default()),
        Stub::new("host", vec![Answer::HangUp, Answer::Ok, Answer::Ok]),
    );
    ask(&w, host.offer("first"), cx);
    cx.run_until_parked();
    w.update(cx, |w, cx| {
        assert!(w.ci_fix_open(cx), "the preview says it is not sure");
        w.dismiss_ci_fix(cx);
        assert!(!w.ci_fix_open(cx));
    });
    // The first message landed and began a turn, so what the card offers has moved on.
    ask(&w, host.offer("second"), cx);
    cx.run_until_parked();
    let got = host.got();
    assert_eq!(got.len(), 2);
    assert_eq!(
        got[0], got[1],
        "the same words went out under a new request"
    );
    // Settled: the next one is a message of its own.
    ask(&w, host.offer("second"), cx);
    cx.run_until_parked();
    let got = host.got();
    assert_ne!(got[2].0, got[0].0);
    assert_eq!(got[2].1, "second");
}

#[gpui::test]
fn leaving_the_board_while_it_sends_forgets_nothing(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let (w, host) = (
        bench(cx, "w", Workspace::default()),
        Stub::new("host", vec![Answer::HangUp, Answer::Ok]),
    );
    ask(&w, host.offer("first"), cx);
    w.update(cx, |w, cx| {
        w.leave_ci_fix(cx);
        assert!(!w.ci_fix_open(cx));
    });
    // Back while it is still under way: that send, and no second one.
    ask(&w, host.offer("second"), cx);
    w.update(cx, |w, cx| w.leave_ci_fix(cx));
    cx.run_until_parked();
    assert_eq!(host.got().len(), 1);
    ask(&w, host.offer("second"), cx);
    cx.run_until_parked();
    let got = host.got();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], got[1]);
}

/// Another machine's session is offered by its card on the window's board and by the drawer
/// of its own workbench.
#[gpui::test]
fn the_card_and_the_drawer_share_what_is_unsettled(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let (window, owner) = (
        bench(cx, "w", Workspace::default()),
        bench(cx, "w", Workspace::default()),
    );
    let host = Stub::new("host", vec![Answer::HangUp, Answer::Ok]);
    ask(&window, host.offer("first"), cx);
    cx.run_until_parked();
    window.update(cx, |w, cx| w.dismiss_ci_fix(cx));
    ask(&owner, host.offer("second"), cx);
    cx.run_until_parked();
    let got = host.got();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], got[1]);
}

#[gpui::test]
fn a_refusal_or_a_send_that_never_left_starts_afresh(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let refused = Answer::Refuse("changed");
    let (w, host) = (
        bench(cx, "w", Workspace::default()),
        Stub::new("host", vec![refused, Answer::Ok]),
    );
    let mut nowhere = host.offer("zeroth");
    nowhere.socket.set_file_name("none");
    ask(&w, nowhere, cx);
    cx.run_until_parked();
    w.update(cx, |w, cx| w.dismiss_ci_fix(cx));
    for turn in ["first", "second"] {
        ask(&w, host.offer(turn), cx);
        cx.run_until_parked();
        w.update(cx, |w, cx| w.dismiss_ci_fix(cx));
    }
    let got = host.got();
    assert_ne!(got[0].0, got[1].0);
    assert_eq!([&*got[0].1, &*got[1].1], ["first", "second"]);
}

/// The host restarted while it was sending: its receipts are still there, under a new
/// instance, which only reopening finds.
#[gpui::test]
fn a_restarted_host_is_asked_about_the_first_try(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let host = Stub::new("host", vec![Answer::HangUp, Answer::Ok, Answer::Ok]);
    let w = bench(cx, "w", Workspace::default());
    let mut before = host.offer("first");
    ask(&w, before.clone(), cx);
    cx.run_until_parked();
    // The preview is still pinned to an instance that is gone.
    before.instance = "gone".into();
    w.update(cx, |w, cx| w.dismiss_ci_fix(cx));
    ask(&w, before, cx);
    cx.run_until_parked();
    assert_eq!(host.got().len(), 1, "sent to an instance nobody looked at");
    w.update(cx, |w, cx| {
        assert!(w.ci_fix_shown(cx).unwrap().unsure(), "that settled nothing");
        w.dismiss_ci_fix(cx);
    });
    ask(&w, host.offer("second"), cx);
    cx.run_until_parked();
    let got = host.got();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], got[1]);
}

#[gpui::test]
fn after_a_day_it_says_the_result_is_lost_and_starts_afresh(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let host = Stub::new("host", vec![Answer::HangUp, Answer::Ok]);
    let w = bench(cx, "w", Workspace::default());
    ask(&w, host.offer("first"), cx);
    cx.run_until_parked();
    // The host forgot the request too, and would type the same one again.
    w.update(cx, |w, cx| {
        cx.default_global::<Tries>()
            .age(Duration::from_secs(86_400));
        w.send_ci_fix(cx);
        assert!(!w.ci_fix_shown(cx).unwrap().sending);
        w.dismiss_ci_fix(cx);
        w.preview_ci_fix(host.offer("second"), cx);
        let shown = w.ci_fix_shown(cx).unwrap();
        assert!(shown.error.is_some() && !shown.unsure());
        w.send_ci_fix(cx);
    });
    cx.run_until_parked();
    let got = host.got();
    assert_eq!(got.len(), 2);
    assert_ne!(got[0].0, got[1].0);
    assert_eq!(got[1].1, "second");
}
