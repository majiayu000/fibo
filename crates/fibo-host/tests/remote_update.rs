//! Codex's 「Update available」 picker at start, through `fibo remote --stdio`: the card
//! waits while it is on the screen and stops as soon as it is gone, even when what follows
//! never lets the screen go quiet. Its 「Hooks need review」 menu takes the same way. The screen is the real one (fixtures/screens/codex).
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::model::shell_quote;
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

fn update_picker() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/codex/update-real.txt")
}

fn needs_you(r: &mut Remote, id: &str) -> bool {
    let list = r.ok(json!({ "op": "list" }));
    let cards = list["terminals"].as_array().unwrap();
    let c: &Value = cards.iter().find(|c| c["id"] == id).unwrap();
    c["needs_you"] == true
}

/// v0.1.4 RC1: after Esc, Codex's working line ticks every second, the screen is never
/// quiet, and the card kept 「要不要更新 Codex」 for the whole turn (16-37 s, 4 of 4).
#[test]
fn skipping_the_update_picker_into_a_running_turn_stops_the_wait_at_once() {
    let h = Host::start();
    let page = update_picker();
    // Esc, then a turn that redraws its working line every 0.2 s, like Codex's timer.
    let script = format!(
        "stty -icanon -echo -isig; cat {}; dd bs=1 count=1 2>/dev/null >/dev/null; n=0; while kill -0 $PPID 2>/dev/null; do n=$((n+1)); printf '\\033[2J\\033[H• Working (%ss • esc to interrupt)\\n\\n› Ask Codex to do anything\\n' $n; sleep 0.2; done",
        shell_quote(&page.to_string_lossy())
    );
    h.launch("x", Path::new("/tmp"), &script);
    let mut r = Remote::open(&h, None, &[]);
    let until = Instant::now() + Duration::from_secs(30);
    while !needs_you(&mut r, "x") {
        assert!(Instant::now() < until, "never asked");
        std::thread::sleep(Duration::from_millis(100));
    }
    r.ok(json!({ "op": "keys", "terminal": "x", "keys": ["esc"], "request": "k" }));
    h.wait_screen("x", "Working");
    let gone = Instant::now() + Duration::from_secs(3);
    while needs_you(&mut r, "x") {
        assert!(
            Instant::now() < gone,
            "still asks to update: {}",
            h.screen("x")
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_named_update_skip_replays_its_receipt_after_the_picker_is_gone() {
    let h = Host::start();
    let page = update_picker();
    let captured = h.root.join("update-keys");
    let script = format!(
        "stty -icanon -echo -isig; cat {}; dd bs=1 count=1 2>/dev/null > {keys}; printf '\\033[2J\\033[HSKIPPED\\n'; cat >> {keys}",
        shell_quote(&page.to_string_lossy()),
        keys = shell_quote(&captured.to_string_lossy()),
    );
    h.launch("x", &h.root, &script);
    h.wait_screen("x", "Update available");

    let mut first = Remote::open(&h, None, &[]);
    let until = Instant::now() + Duration::from_secs(10);
    while !needs_you(&mut first, "x") {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(30));
    }
    let view = first.ok(json!({ "op": "list" }));
    let card = view["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "x")
        .unwrap();
    let instance = card["wait_instance"]
        .as_str()
        .expect("observed update menu");
    let choose = |instance: &str, request: &str| {
        json!({
            "op": "update", "terminal": "x", "update": {"instance":instance,"accept":false}, "request": request
        })
    };
    first.error(choose("another", "wrong"));
    assert!(!captured.exists() || std::fs::read(&captured).unwrap().is_empty());
    let skip = choose(instance, "skip-once");
    let receipt = first.ok(skip.clone());
    assert_eq!(receipt, json!({}));
    h.wait_screen("x", "SKIPPED");
    assert_eq!(std::fs::read(&captured).unwrap(), [0x1b]);
    drop(first);

    let mut reconnected = Remote::open(&h, None, &[]);
    assert_eq!(reconnected.ok(skip.clone()), receipt);
    let error = reconnected.error(json!({
        "op": "update", "terminal": "x", "update": false, "request": "skip-without-picker"
    }));
    assert!(error.contains("它已经不在问要不要更新了"), "{error}");
    reconnected.ok(json!({
        "op": "hello", "version": fibo_remote::protocol::VERSION, "client": "phone-2"
    }));
    let other = reconnected.error(skip);
    assert!(other.contains("它已经不在问要不要更新了"), "{other}");
    assert_eq!(std::fs::read(captured).unwrap(), [0x1b]);
}

#[test]
fn a_replayed_update_skip_waits_while_the_picker_is_still_on_screen() {
    let h = Host::start();
    let page = update_picker();
    let captured = h.root.join("update-keys");
    let dismiss = h.root.join("dismiss-picker");
    let script = format!(
        "stty -icanon -echo -isig; cat {}; dd bs=1 count=1 2>/dev/null > {keys};
         until [ -f {dismiss} ]; do sleep 0.05; done;
         printf '\\033[2J\\033[HSKIPPED\\n'; cat >> {keys}",
        shell_quote(&page.to_string_lossy()),
        keys = shell_quote(&captured.to_string_lossy()),
        dismiss = shell_quote(&dismiss.to_string_lossy()),
    );
    h.launch("x", &h.root, &script);
    h.wait_screen("x", "Update available");
    let mut first = Remote::open(&h, None, &[]);
    let mut reconnected = Remote::open(&h, None, &[]);
    let skip = json!({ "op": "update", "terminal": "x", "update": false, "request": "skip-once" });

    std::thread::scope(|scope| {
        let original = skip.clone();
        let first = scope.spawn(move || first.ok(original));
        let until = Instant::now() + Duration::from_secs(4);
        while std::fs::read(&captured).as_deref().ok() != Some(&[0x1b]) {
            assert!(Instant::now() < until, "the picker never received Escape");
            std::thread::sleep(Duration::from_millis(20));
        }
        let (sent, reply) = std::sync::mpsc::channel();
        scope.spawn(move || sent.send(reconnected.ask(skip)).unwrap());
        let before_dismiss = reply.recv_timeout(Duration::from_millis(250));
        std::fs::write(&dismiss, []).unwrap();
        assert_eq!(
            before_dismiss,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        );
        assert_eq!(first.join().unwrap(), json!({}));
        assert_eq!(
            reply.recv_timeout(Duration::from_secs(3)).unwrap()["ok"],
            json!({})
        );
    });
    h.wait_screen("x", "SKIPPED");
    assert_eq!(std::fs::read(captured).unwrap(), [0x1b]);
}

/// Codex 0.179 with an updated plugin: the phone could neither tell what it asked nor get past
/// it (12-24). A message typed there could pick 「2. Trust all and continue」 with a digit.
#[test]
fn hooks_to_review_reach_the_phone_which_can_only_go_on_without_them() {
    let h = Host::start();
    let page = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/screens/codex/hooks-narrow44-real.txt");
    let captured = h.root.join("hooks-keys");
    let script = format!(
        "stty -icanon -echo -isig; cat {}; dd bs=1 count=1 2>/dev/null > {keys}; printf '\\033[2J\\033[HSTARTED\\n'; cat >> {keys}",
        shell_quote(&page.to_string_lossy()),
        keys = shell_quote(&captured.to_string_lossy()),
    );
    h.launch("x", &h.root, &script);
    let mut r = Remote::open(&h, None, &[]);
    let until = Instant::now() + Duration::from_secs(10);
    while !needs_you(&mut r, "x") {
        assert!(Instant::now() < until, "never asked: {}", h.screen("x"));
        std::thread::sleep(Duration::from_millis(30));
    }
    let list = r.ok(json!({ "op": "list" }));
    let cards = list["terminals"].as_array().unwrap();
    let card = cards.iter().find(|t| t["id"] == "x").unwrap();
    assert_eq!(card["hooks"]["question"], "4 hooks are new or changed.");
    let choose = |instance: &str, accept: bool, request: &str| {
        json!({
            "op": "hooks", "terminal": "x", "hooks": {"instance":instance,"accept":accept}, "request": request
        })
    };
    let instance = card["wait_instance"].as_str().expect("observed menu");
    r.error(choose(instance, true, "trust"));
    r.error(choose("another", false, "wrong"));
    let typed = r.error(json!({
        "op": "send", "terminal": "x", "text": "2 things to do", "enter": true, "request": "message"
    }));
    assert!(typed.contains("hook"), "{typed}");
    assert!(
        std::fs::read(&captured).unwrap_or_default().is_empty(),
        "nothing was pressed"
    );
    assert_eq!(r.ok(choose(instance, false, "skip")), json!({}));
    h.wait_screen("x", "STARTED");
    assert_eq!(std::fs::read(&captured).unwrap(), [0x1b]);
    let until = Instant::now() + Duration::from_secs(5);
    while needs_you(&mut r, "x") {
        assert!(Instant::now() < until, "still asks");
        std::thread::sleep(Duration::from_millis(50));
    }
}
