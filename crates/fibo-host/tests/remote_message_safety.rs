//! Real PTY writes through the phone endpoint: chat must never answer a menu.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::{model::shell_quote, protocol::*};
use serde_json::json;
use std::{fs, time::Duration};

#[test]
fn approval_blocks_text_images_queue_steer_and_sendnow() {
    let h = Host::start();
    let mut phone = Remote::open(&h, None, &[]);
    for (agent, screen) in [
        (
            "claude",
            include_str!("fixtures/screens/claude/approval-bash-tip.txt"),
        ),
        (
            "codex",
            include_str!("fixtures/screens/codex/approval-cargo-test.txt"),
        ),
    ] {
        let captured = h.root.join(format!("{agent}-input"));
        let script = h.root.join(format!("{agent}.py"));
        fs::write(&script, format!(
            "import os,tty\ntty.setraw(0)\nf=open({path},'wb',buffering=0)\nprint({screen},flush=True)\nwhile True:\n b=os.read(0,1)\n f.write(b)\n if b==b'\\x1b': print('\\x1b[2J\\x1b[HREADY',flush=True)\n if b==b'\\r': print('SENT',flush=True)\n",
            path=serde_json::to_string(&captured.to_string_lossy()).unwrap(),
            screen=serde_json::to_string(&screen.replace('\n', "\r\n")).unwrap(),
        )).unwrap();
        let body = format!("python3 {}", shell_quote(&script.to_string_lossy()));
        if agent == "claude" {
            h.claude(agent, &h.root, &[json!({"type":"user","uuid":"u","cwd":h.root,"entrypoint":"cli","userType":"external","message":{"content":"phone-walk safety"}})], &body);
        } else {
            let started = json!({
                "type": "event_msg", "timestamp": "2026-12-02T12:00:00Z",
                "payload": { "type": "task_started", "turn_id": "approval-turn" },
            });
            h.codex(agent, &h.root, &[started], &body);
        }
        h.wait_screen(agent, "Yes");
        let session = h.workspace().current_agent(agent).unwrap().id.clone();
        let image = phone.ok(json!({"op":"image","data":"iVBORw0KGgo="}));
        for extra in [
            json!({}),
            json!({"how":"queue"}),
            json!({"how":"steer"}),
            json!({"images":[image["path"]]}),
        ] {
            // Missing optional session metadata cannot bypass the host guard.
            let mut request =
                json!({"op":"send","terminal":agent,"text":"NO-APPROVAL","enter":true});
            request
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let error = phone.error(request);
            assert!(
                error.contains("审批") || error.contains("approval"),
                "{agent}: {error}"
            );
        }
        // Current clients send the displayed session and turn. Exercise the menu guard
        // with that contract, and separately check that a stale client cannot omit them.
        let legacy = phone.error(json!({"op":"sendnow","terminal":agent}));
        assert!(legacy.contains("对话和轮次"), "{legacy}");
        let error = phone.error_control(json!({"op":"sendnow","terminal":agent}));
        assert!(
            error.contains("审批")
                || error.contains("approval")
                || error.contains("排队的消息")
                || error.contains("queued messages"),
            "{agent}: {error}"
        );
        assert!(h
            .call(Request::SendText {
                id: agent.into(),
                session: None,
                text: "direct".into(),
                submit: true
            })
            .is_err());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            fs::read(&captured).unwrap(),
            b"",
            "{agent}: text/image paths must not enter the menu"
        );
        // What the phone's outbox does: the message goes again under its first request id.
        let queued = json!({"op":"send","terminal":agent,"text":"queued","enter":true,"request":format!("outbox-{agent}")});
        let error = phone.error(queued.clone());
        assert!(
            error.contains("审批") || error.contains("approval"),
            "{agent}: {error}"
        );
        let question = phone.ok(json!({"op":"ask","terminal":agent}))["question"]
            .as_str()
            .unwrap()
            .to_owned();
        phone.ok(json!({"op":"answer","terminal":agent,"question":question,"allow":false}));
        h.wait_screen(agent, "READY");
        if agent == "codex" {
            phone.error_control(json!({"op":"sendnow","terminal":agent}));
            assert_eq!(
                fs::read(&captured).unwrap(),
                b"\x1b",
                "Codex received no extra Enter"
            );
        }
        phone.ok(json!({"op":"send","terminal":agent,"session":session,"text":"explanation","enter":true}));
        h.wait_screen(agent, "SENT");
        assert_eq!(
            fs::read(&captured).unwrap(),
            b"\x1bexplanation\r",
            "only explicit denial and later chat reach the PTY"
        );
        phone.ok(queued);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(
            fs::read(&captured).unwrap(),
            b"\x1bexplanation\rqueued\r",
            "{agent}: a message refused during the approval is typed when sent again under the same request id"
        );
    }
}

#[test]
fn approval_opened_by_paste_blocks_the_later_enter() {
    let h = Host::start();
    let captured = h.root.join("race-input");
    let script = h.root.join("race.py");
    fs::write(&script, format!(
        "import os,tty\ntty.setraw(0)\nf=open({},'wb',buffering=0)\nprint('READY',flush=True)\nf.write(os.read(0,1))\nprint('\\r\\nBash command\\r\\n touch forbidden\\r\\nDo you want to proceed?\\r\\n> 1. Yes\\r\\n  2. No',flush=True)\nwhile True: f.write(os.read(0,1))\n",
        serde_json::to_string(&captured.to_string_lossy()).unwrap()
    )).unwrap();
    h.launch(
        "race",
        &h.root,
        &format!("python3 {}", shell_quote(&script.to_string_lossy())),
    );
    h.wait_screen("race", "READY");
    let error = h
        .call(Request::SendText {
            id: "race".into(),
            session: None,
            text: "x".into(),
            submit: true,
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("审批") || error.to_string().contains("approval"),
        "{error}"
    );
    assert_eq!(
        fs::read(captured).unwrap(),
        b"x",
        "Enter must not follow the paste into the new approval"
    );
}

#[test]
fn concurrent_cli_sends_submit_two_complete_messages_in_plain_and_bracketed_modes() {
    use std::process::Command;
    use std::sync::Barrier;
    use std::thread;

    let h = Host::start();
    for (id, bracketed) in [("plain", false), ("bracketed", true)] {
        let captured = h.root.join(format!("{id}-input"));
        let script = h.root.join(format!("{id}.py"));
        fs::write(
            &script,
            format!(
                r#"import os, tty
tty.setraw(0)
with open({captured}, 'wb', buffering=0) as received:
    os.write(1, {mode} + b'READY')
    count = 0
    while count < 2:
        chunk = os.read(0, 4096)
        received.write(chunk)
        count += chunk.count(b'\r')
    os.write(1, b'\r\nDELIVERED')
    while os.read(0, 4096):
        pass
"#,
                captured = serde_json::to_string(&captured.to_string_lossy()).unwrap(),
                mode = if bracketed { r"b'\x1b[?2004h'" } else { "b''" },
            ),
        )
        .unwrap();
        h.launch(
            id,
            &h.root,
            &format!("python3 {}", shell_quote(&script.to_string_lossy())),
        );
        h.wait_screen(id, "READY");

        let barrier = Barrier::new(2);
        thread::scope(|scope| {
            let send = |text| {
                barrier.wait();
                let result = Command::new(env!("CARGO_BIN_EXE_fibo"))
                    .args(["send", "--runtime"])
                    .arg(&h.root)
                    .args([id, text, "--enter"])
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{:?}", result);
            };
            let first = scope.spawn(move || send("payload-A"));
            let second = scope.spawn(move || send("payload-C"));
            first.join().unwrap();
            second.join().unwrap();
        });

        h.wait_screen(id, "DELIVERED");
        let submit = |text| {
            if bracketed {
                format!("\x1b[200~{text}\x1b[201~\r")
            } else {
                format!("{text}\r")
            }
        };
        let a = submit("payload-A");
        let c = submit("payload-C");
        let got = fs::read(&captured).unwrap();
        assert!(
            got == format!("{a}{c}").as_bytes() || got == format!("{c}{a}").as_bytes(),
            "{id}: PTY received {got:?}"
        );
        eprintln!("{id}: PTY received {:?}", String::from_utf8_lossy(&got));
    }
}

#[test]
fn mismatched_phone_version_cannot_send_after_a_failed_hello() {
    let h = Host::start();
    let mut phone = Remote::open(&h, None, &[]);
    for version in [serde_json::Value::Null, json!(1), json!(999)] {
        let error = phone.error(json!({"op":"hello", "version":version}));
        assert!(
            error.contains("更新") || error.contains("Update"),
            "{error}"
        );
        let error = phone.error(json!({"op":"send", "terminal":"unused", "text":"blocked"}));
        assert!(error.contains("hello"), "{error}");
    }
    phone.ok(json!({"op":"hello", "version":fibo_remote::protocol::VERSION}));
    phone.ok(json!({"op":"ping"}));
}

/// The 11-17 walk: Codex in a 31-column side pane wraps its question, options and footer.
/// The phone must get an approval it can answer, and no message may reach the menu; nor
/// may one reach a 「1. Yes」 menu whose question no rule knows.
#[test]
fn a_wrapped_or_unknown_approval_still_blocks_chat() {
    let h = Host::start();
    let mut phone = Remote::open(&h, None, &[]);
    let unknown = "• Running rm -rf build\n\n  Allow this command to run?\n\n› 1. Yes, proceed (y)\n  2. No (esc)\n\n  Press enter to confirm\n";
    // The whole OpenCode 1.19.5 panel at 17 columns. Even without a
    // recognised session, Enter would pick the selected button.
    let clipped = "  ┃
  ┃  △Permis
  ┃   sion r
  ┃   equire
  ┃   d
  ┃    → Rea
  ┃
  ┃   Allow   All
  ┃    once    al
  ┃           ys
  ┃
  ┃  ctrl+f   ⇆
  ┃  fullscr  sel
  ┃  een
  ┃";
    for (id, screen) in [
        (
            "narrow",
            include_str!("fixtures/screens/codex/approval-narrow-wrapped-real.txt"),
        ),
        ("unknown", unknown),
        ("clipped", clipped),
    ] {
        let captured = h.root.join(format!("{id}-input"));
        let script = h.root.join(format!("{id}.py"));
        fs::write(&script, format!(
            "import os,tty\ntty.setraw(0)\nf=open({path},'wb',buffering=0)\nprint({screen},flush=True)\nwhile True:\n b=os.read(0,1)\n f.write(b)\n if b==b'\\x1b': print('\\x1b[2J\\x1b[HREADY',flush=True)\n",
            path=serde_json::to_string(&captured.to_string_lossy()).unwrap(),
            screen=serde_json::to_string(&screen.replace('\n', "\r\n")).unwrap(),
        )).unwrap();
        let cmd = format!("python3 {}", shell_quote(&script.to_string_lossy()));
        let mut send = json!({"op":"send","terminal":id,"text":"phone-walk","enter":true});
        if id == "clipped" {
            h.launch(id, &h.root, &cmd);
            h.wait_screen(id, "ctrl+f");
            send["draft"] = "ask".into();
            send["request"] = "same-request".into();
        } else {
            h.codex(id, &h.root, &[], &cmd);
            h.wait_screen(id, "Yes, proceed");
        }
        // The walk sent twice: a soft warning, then the message went in.
        for _ in 0..2 {
            let error = phone.error(send.clone());
            assert!(
                error.contains("审批") || error.contains("approval"),
                "{id}: {error}"
            );
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            fs::read(&captured).unwrap(),
            b"",
            "{id}: chat must not enter the menu"
        );
        if id == "narrow" {
            let ask = phone.ok(json!({"op":"ask","terminal":id}));
            assert_eq!(
                ask["question"],
                "Would you like to run the following command?"
            );
            let question = ask["question"].as_str().unwrap().to_owned();
            phone.ok(json!({"op":"answer","terminal":id,"question":question,"allow":false}));
            h.wait_screen(id, "READY");
            assert_eq!(
                fs::read(&captured).unwrap(),
                b"\x1b",
                "only the denial is typed"
            );
        }
    }
}

#[test]
fn codex_follow_up_opens_then_accepts_only_a_choice_for_the_current_question() {
    let h = Host::start();
    let script = h.root.join("followup.py");
    fs::write(&script, r#"import os, select, time, tty
tty.setraw(0)
def show(s):
    print('\x1b[2J\x1b[H• Queued follow-up inputs\r\n' + s.replace('\n', '\r\n'), flush=True)
# The question arrives mid-turn, after the initial read on binding.
for i in range(25):
    print(f'\rWorking ({i})', flush=True)
    time.sleep(.1)
show('  ? 1 question · 9s\n    ⇧← to answer\n\n› Ask Codex to do anything')
while not select.select([0], [], [], .1)[0]:
    os.write(1, b'\x1b[?25l')
got = b''
while len(got) < 6:
    got += os.read(0, 6-len(got))
assert got == b'\x1b[1;2D', got
for label in ['Star', 'Moon']:
    show(f'\n  2. Which shape?\n\n  › 1. Circle\n    2. {label}\n    3. Triangle\n    4. Other\n\n  enter submit   ⌃] skip   ⇧→ main prompt')
    while not os.path.exists('changed'):
        # Codex keeps redrawing the working indicator while a follow-up is open.
        os.write(1, b'\x1b[?25l')
        time.sleep(.1)
with open('received','wb',buffering=0) as out:
    while True:
        out.write(os.read(0,4096))
        print('\x1b[2J\x1b[HDONE',flush=True)
"#).unwrap();
    let start = json!({"type":"event_msg","timestamp":"2026-12-18T17:00:00Z","payload":{"type":"task_started","turn_id":"quiz"}});
    h.codex(
        "q",
        &h.root,
        &[start],
        &format!("python3 {}", shell_quote(&script.to_string_lossy())),
    );
    let mut phone = Remote::open(&h, None, &[]);
    let mut menu = |needle: &str| {
        let until = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let list = phone.ok(json!({"op":"list"}));
            let c = &list["terminals"][0];
            if c["phase"] == "waiting"
                && c["wait_instance"].is_string()
                && (c["wait_kind"] == needle
                    || c["waiting"].as_str().unwrap_or_default().contains(needle))
            {
                break c.clone();
            }
            assert!(
                std::time::Instant::now() < until,
                "missing {needle}: {c}, screen {:?}",
                h.screen("q")
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let key = |c: &serde_json::Value, k: &str| {
        json!({"op":"keys","terminal":"q","keys":{
            "key":k,"session":c["session"],"turn":c["turn"],"instance":c["wait_instance"]
        }})
    };
    let mut writer = Remote::open(&h, None, &[]);
    let folded = menu("queued_question");
    for k in ["esc", "2", "enter"] {
        writer.error(key(&folded, k));
    }
    writer.ok(key(&folded, "shift-left"));
    let old = menu("2. Star");
    fs::write(h.root.join("changed"), "").unwrap();
    let current = menu("2. Moon");
    writer.error(key(&old, "2"));
    for how in ["queue", "steer"] {
        writer
            .error(json!({"op":"send","terminal":"q","text":"phone-walk","how":how,"enter":true}));
    }
    writer.ok(key(&current, "2"));
    h.wait_screen("q", "DONE");
    writer.error(key(&current, "2"));
    assert_eq!(fs::read(h.root.join("received")).unwrap(), b"2");
}

#[test]
fn codex_answers_stay_on_the_current_question_and_never_submit_a_replacement_menu() {
    let h = Host::start();
    let script = h.root.join("questions.py");
    fs::write(&script, r#"import os, time, tty
tty.setraw(0)
out = open("got","wb",buffering=0)
def take(n):
    buf = b''
    while len(buf) < n:
        buf += os.read(0,n-len(buf))
    out.write(buf)
    return buf
def show(body):
    print('\x1b[2J\x1b[H\x1b[?2004h• Queued follow-up inputs\r\n' + body.replace('\n','\r\n'),flush=True)
def paste(text):
    want = b'\x1b[200~' + text.encode() + b'\x1b[201~'
    assert take(len(want)) == want
def submit():
    assert take(1)==b'\r'
time.sleep(1)
folded = '  ? 2 questions\n    ⇧← to answer\n\n› Ask Codex to do anything'
show(folded)
paste('keep working')
submit()
show(folded)
assert take(6)==b'\x1b[1;2D'
footer = '\n\n  enter submit   ⌃] skip   ⇧→ main prompt'
show('\n  1 of 2\n  Which one?\n\n  › 1. Red\n    2. Blue\n    3. Other' + footer + '\n  ⇧← next question')
paste('both')
time.sleep(.2)
show('\n  1 of 2\n  Which one?\n\n    1. Red\n    2. Blue\n  › 3. both' + footer + '\n  ⇧← next question')
submit()
show('\n  How?\n\n  Type your answer' + footer)
paste('并排比较')
show('\n  How?\n\n  并排比较' + footer)
submit()
show('\n  Again?\n\n  Type your answer' + footer)
paste('never approve')
print('\x1b[2J\x1b[HWould you like to run this command?\r\n› 1. Yes, proceed\r\n  2. No',flush=True)
while True: out.write(os.read(0,4096))
"#).unwrap();
    let start = json!({"type":"event_msg","timestamp":"2026-12-18T17:00:00Z","payload":{"type":"task_started","turn_id":"quiz"}});
    h.codex(
        "q",
        &h.root,
        &[start],
        &format!("python3 {}", shell_quote(&script.to_string_lossy())),
    );
    let mut phone = Remote::open(&h, None, &[]);
    let mut writer = Remote::open(&h, Some("full"), &[]);
    let mut wait = |kind: &str, title: &str| {
        let start = std::time::Instant::now();
        loop {
            let c = phone.ok(json!({"op":"list"}))["terminals"][0].clone();
            if c["wait_kind"] == kind
                && c["wait_instance"].is_string()
                && c["waiting"].as_str().is_some_and(|s| s.contains(title))
            {
                return c;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "missing {kind} {title}: {c}"
            );
            std::thread::sleep(Duration::from_millis(80));
        }
    };
    let sequence = std::cell::Cell::new(0);
    let action = |c: &serde_json::Value, field: &str, value: &str| {
        sequence.set(sequence.get() + 1);
        json!({"op":"keys","terminal":"q","request":format!("key-{}", sequence.get()),"keys":{
            (field):value,"session":c["session"],"turn":c["turn"],"instance":c["wait_instance"]
        }})
    };
    let chat = |text: &str| json!({"op":"send","terminal":"q","text":text,"enter":true});
    let folded = wait("queued_question", "");
    writer.error(action(&folded, "answer", "wrong target"));
    writer.ok(chat("keep working"));
    let folded = wait("queued_question", "");
    writer.ok(action(&folded, "key", "shift-left"));
    let first = wait("question", "Which one?");
    assert!(first["waiting"]
        .as_str()
        .unwrap()
        .ends_with("1. Red\n2. Blue"));
    writer.error(chat("not an answer"));
    for key in ["3", "enter", "esc"] {
        writer.error(action(&first, "key", key));
    }
    for text in ["", "  ", "\u{1b}[201~", "ok\rno"] {
        writer.error(action(&first, "answer", text));
    }
    let mut answer = action(&first, "answer", "both");
    Remote::open(&h, Some("view"), &[]).error(answer.clone());
    writer.ok(answer.clone());
    let second = wait("question", "How?");
    // A retry after a lost reply can confirm the receipt. It cannot answer the next question.
    writer.ok(answer.clone());
    answer["keys"]["answer"] = json!("different");
    writer.error(answer);
    writer.error(action(&first, "answer", "both"));
    writer.error(action(&second, "key", "1"));
    writer.error(chat("not an answer"));
    writer.ok(action(&second, "answer", "并排比较"));
    let last = wait("question", "Again?");
    writer.error(action(&last, "answer", "never approve"));
    h.wait_screen("q", "Yes, proceed");
    assert_eq!(fs::read_to_string(h.root.join("got")).unwrap(),
        "\x1b[200~keep working\x1b[201~\r\x1b[1;2D\x1b[200~both\x1b[201~\r\x1b[200~并排比较\x1b[201~\r\x1b[200~never approve\x1b[201~");
}

#[test]
fn a_message_refused_before_typing_is_typed_when_sent_again() {
    let h = Host::start();
    let captured = h.root.join("resent");
    let script = h.root.join("resent.py");
    // One line only, until it is told it may take a paste: no bracketed paste at first.
    fs::write(&script, format!(
        "import os,time,tty\ntty.setraw(0)\nf=open({},'wb',buffering=0)\nprint('READY',flush=True)\nwhile not os.path.exists({}): time.sleep(.02)\nprint('\\x1b[?2004hPASTE',flush=True)\nwhile True: f.write(os.read(0,4096))\n",
        json!(captured.to_string_lossy()),
        json!(h.root.join("go").to_string_lossy()),
    )).unwrap();
    h.launch(
        "resent",
        &h.root,
        &format!("python3 {}", shell_quote(&script.to_string_lossy())),
    );
    h.wait_screen("resent", "READY");
    let mut phone = Remote::open(&h, None, &[]);
    let message = json!({"op":"send","terminal":"resent","text":"two\nlines","enter":true,"request":"outbox-lines"});
    phone.error(message.clone());
    fs::write(h.root.join("go"), "").unwrap();
    h.wait_screen("resent", "PASTE");
    phone.ok(message.clone());
    // Typed once: from here on the id has its answer.
    phone.ok(message);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        fs::read(&captured).unwrap(),
        b"\x1b[200~two\nlines\x1b[201~\r"
    );
}
