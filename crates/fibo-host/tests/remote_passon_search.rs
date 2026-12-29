//! Handing a conversation its usage limit stopped to another Agent (`passon`, `passonstart`)
//! and finding words in saved messages (`search`), through `fibo remote --stdio`.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use fibo_core::model::{shell_quote, Edit, Space};
use fibo_core::protocol::Request;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn script(path: &Path, body: &str) {
    fibo_platform::test_program::write(path, format!("#!/bin/sh\n{body}\n"));
}

/// A login shell that finds a `claude` which writes down what it was started with and waits.
/// In this process's environment before its host starts, as in `remote_actions.rs`.
fn claude_writing_to(told: &Path) -> PathBuf {
    let bin = std::env::temp_dir().join(format!("kl-bin-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&bin).unwrap();
    let to = shell_quote(&told.to_string_lossy());
    script(
        &bin.join("claude"),
        &format!("for a in \"$@\"; do printf '%s\\n' \"$a\"; done >> {to}; echo STARTED >> {to}; exec sleep 60"),
    );
    let shell = bin.join("zsh");
    script(
        &shell,
        &format!(
            "while [ \"$1\" = -l ] || [ \"$1\" = -i ]; do shift; done\nPATH={}:$PATH\nexec /bin/sh \"$@\"",
            shell_quote(&bin.to_string_lossy())
        ),
    );
    for warm in [&shell, &bin.join("claude")] {
        // macOS checks a new file the first time it runs.
        let mut c = std::process::Command::new("/bin/sh")
            .arg("-n")
            .arg(warm)
            .spawn()
            .unwrap();
        c.wait().unwrap();
    }
    std::env::set_var("SHELL", &shell);
    bin
}

fn event(payload: Value) -> Value {
    json!({"type":"event_msg","timestamp":jiff::Timestamp::now().to_string(),"payload":payload})
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(t) = f() {
            return t;
        }
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn card(r: &mut Remote, id: &str) -> Value {
    let list = r.ok(json!({ "op": "list" }));
    (list["terminals"].as_array().unwrap().iter())
        .find(|c| c["id"] == id)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_phone_reads_the_handover_and_starts_exactly_that_once() {
    let told = std::env::temp_dir().join(format!("kl-told-{}", uuid::Uuid::new_v4().simple()));
    let bin = claude_writing_to(&told);
    let h = Host::start();
    let work = scratch(&h, "work");
    let at = (jiff::Zoned::now().checked_add(jiff::Span::new().days(1))).unwrap();
    let limit = format!(
        "You’ve hit your usage limit. Try again at {} 7:04 AM.",
        at.strftime("%b %-d, %Y")
    );
    let log = h.codex(
        "t",
        &work,
        &[
            event(json!({"type":"task_started","turn_id":"t1"})),
            event(json!({"type":"user_message","message":"rename the parser, token ghp_0123456789abcdefghijABCDEFGHIJ"})),
            event(json!({"type":"task_complete","turn_id":"t1","last_agent_message":null,
                "error":{"message":limit,"codex_error_info":"usage_limit_exceeded"}})),
        ],
        "echo READY; read done",
    );
    let mut r = Remote::open(&h, None, &[]);
    let offered = until("never offered", || {
        Some(card(&mut r, "t")).filter(|c| c["pass_on"].is_array())
    });
    assert_eq!(offered["pass_on"], json!(["claude"]), "never to itself");
    let on = |op: &str, more: Value| {
        let mut ask = json!({ "op": op, "session": offered["session"], "turn": offered["turn"] });
        (ask.as_object_mut().unwrap()).extend(more.as_object().unwrap().clone());
        ask
    };

    // Reading starts nothing, and what goes to another provider has its secrets hidden.
    let shown = r.ok(on("passon", json!({})));
    assert_eq!(
        shown["agents"],
        json!([{ "id": "claude", "name": "Claude Code" }])
    );
    let text = shown["text"].as_str().unwrap().to_owned();
    assert!(text.contains("rename the parser") && text.contains(&*log.to_string_lossy()));
    assert!(!text.contains("ghp_"), "{text}");
    assert_eq!(h.workspace().terminals.len(), 1);

    let start = |text: &str, to: &str, request: &str| {
        on(
            "passonstart",
            json!({ "to": to, "text": text, "request": request }),
        )
    };
    for role in ["view", "answer"] {
        let mut phone = Remote::open(&h, Some(role), &[]);
        assert!(!phone.ops().iter().any(|o| o.starts_with("passon")));
        phone.error(on("passon", json!({})));
        phone.error(start(&text, "claude", "no"));
    }
    r.error(start("something else to do", "claude", "edited"));
    r.error(start(&text, "codex", "itself"));
    r.error(on("passonstart", json!({ "to": "claude", "text": text })));
    let mut moved = start(&text, "claude", "moved");
    moved["turn"] = "another-turn".into();
    r.error(moved);
    // The conversation said more after the phone read it.
    let said = event(json!({"type":"agent_message","message":"one more thing"}));
    writeln!(
        (fs::OpenOptions::new().append(true).open(&log)).unwrap(),
        "{said}"
    )
    .unwrap();
    let text = until("the new words never came", || {
        let now = r.ask(on("passon", json!({})))["ok"]["text"]
            .as_str()?
            .to_owned();
        (now != text).then_some(now)
    });
    r.error(start(shown["text"].as_str().unwrap(), "claude", "stale"));
    assert_eq!(h.workspace().terminals.len(), 1);
    assert!(!told.exists(), "nothing started yet");

    let first = r.ok(start(&text, "claude", "go"));
    let opened = first["terminal"].as_str().unwrap().to_owned();
    until("claude never started", || {
        (fs::read_to_string(&told).ok()?.contains("STARTED")).then_some(())
    });
    assert!(fs::read_to_string(&told).unwrap().contains(&text));
    // The reply was lost: the same request again, on a new connection too.
    assert_eq!(r.ok(start(&text, "claude", "go")), first);
    let mut again = Remote::open(&h, None, &[]);
    assert_eq!(again.ok(start(&text, "claude", "go")), first);
    // The old conversation went on meanwhile: still the first reply.
    writeln!(
        (fs::OpenOptions::new().append(true).open(&log)).unwrap(),
        "{}",
        event(json!({"type":"task_started","turn_id":"t2"}))
    )
    .unwrap();
    until("still offered on a turn that goes on", || {
        card(&mut r, "t")["pass_on"].is_null().then_some(())
    });
    assert_eq!(r.ok(start(&text, "claude", "go")), first);
    r.error(start(&text, "claude", "another"));
    let w = h.workspace();
    assert_eq!(w.terminals.len(), 2);
    assert!(w.terminals.iter().any(|t| t.id == opened));
    let told_text = fs::read_to_string(&told).unwrap();
    assert_eq!(told_text.matches("STARTED").count(), 1);
    fs::remove_dir_all(bin).unwrap();
    fs::remove_file(told).unwrap();
}

#[test]
fn the_first_hit_in_a_space_is_on_page_one_even_when_it_is_61st_globally() {
    let h = Host::start_over(|root| {
        let logs = root.join("logs/claude/project");
        fs::create_dir_all(&logs).unwrap();
        let now = fibo_core::content::now();
        for (cwd, range) in [("/usr/project", 0..60), ("/archive/project", 60..61)] {
            let id = uuid::Uuid::new_v4().to_string();
            let mut log = fs::File::create(logs.join(format!("{id}.jsonl"))).unwrap();
            for n in range {
                let row = json!({
                    "sessionId":id, "cwd":cwd, "entrypoint":"cli", "userType":"external",
                    "type":"user", "uuid":format!("u{n}"), "timestamp":now - n,
                    "message":{"content":format!("spacescope-61 {n}")},
                });
                writeln!(log, "{row}").unwrap();
            }
        }
    });
    h.call(Request::Edit {
        request: None,
        edit: Edit::AddSpace(Space {
            id: "s1".into(),
            name: "sys".into(),
            cwd: "/archive/project".into(),
        }),
    })
    .unwrap();
    until("both logs indexed", || {
        (h.workspace().agent_sessions.len() == 2).then_some(())
    });
    let mut phone = Remote::open(&h, Some("view"), &[]);
    let mut global = json!({ "op": "search", "query": "spacescope-61" });
    for _ in 0..3 {
        let page = phone.ok(global.clone());
        let hits = page["matches"].as_array().unwrap();
        assert_eq!(hits.len(), 20);
        assert!(hits.iter().all(|hit| hit["space"] == "s"));
        global["before"] = page["next"].clone();
    }
    let last = phone.ok(global);
    assert_eq!(last["matches"].as_array().unwrap().len(), 1);
    assert_eq!(last["matches"][0]["space"], "s1");
    assert!(last["next"].is_null());
    let scoped = phone.ok(json!({ "op": "search", "query": "spacescope-61", "space_name": "sys" }));
    assert_eq!(scoped, last);
}

#[test]
fn a_phone_finds_words_in_saved_messages_a_page_at_a_time() {
    let h = Host::start();
    let work = scratch(&h, "work");
    let line = |kind: &str, content: Value| json!({"type":kind,"uuid":uuid::Uuid::new_v4().to_string(),"cwd":work,"entrypoint":"cli","userType":"external","message":{"content":content}});
    let said = |text: &str| line("user", text.into());
    let mixed = "🙂 Cafe\u{301} 手机 / Café 手机!";
    let reply = |text: &str| line("assistant", json!([{"type":"text","text":text}]));
    h.claude(
        "t",
        &work,
        &[
            said("把解析器 Parser 改名"),
            reply("PARSER 已改名"),
            reply("parser key ghp_0123456789abcdefghijABCDEFGHIJ"),
            said(mixed),
            said("谢谢"),
        ],
        "read done",
    );
    let mut r = Remote::open(&h, Some("view"), &[]);
    assert!(r.ops().iter().any(|o| o == "search"), "as reading chat");
    let ask = |more: Value| {
        let mut ask = json!({ "op": "search", "query": "parser" });
        (ask.as_object_mut().unwrap()).extend(more.as_object().unwrap().clone());
        ask
    };
    let all = until("never found", || {
        Some(r.ok(ask(json!({})))).filter(|f| f["matches"].as_array().unwrap().len() == 3)
    });
    let session = card(&mut r, "t")["session"].clone();
    for m in all["matches"].as_array().unwrap() {
        assert_eq!((&m["session"], &m["terminal"]), (&session, &json!("t")));
        assert_eq!(m["agent"], "claude");
        assert!(!m["text"].as_str().unwrap().contains("ghp_"), "{m}");
    }
    assert!(all["next"].is_null());
    assert_eq!(r.ok(ask(json!({ "space_name": null }))), all);
    assert_eq!(r.ok(ask(json!({ "space_name": "Tests" }))), all);
    assert_eq!(
        r.ok(ask(json!({ "space_name": "missing" }))),
        json!({ "matches": [] })
    );
    r.error(ask(json!({ "space_name": ["Tests"] })));

    for query in [" Café 手机 ", "Cafe\u{301} 手机"] {
        let page = r.ok(ask(json!({ "query": query })));
        let hit = &page["matches"][0];
        assert_eq!(hit["text"], mixed);
        assert_eq!(hit["highlights"], json!([[3, 11], [14, 21]]));
    }

    let first = r.ok(ask(json!({ "limit": 2 })));
    assert_eq!(first["matches"].as_array().unwrap().len(), 2);
    let rest = r.ok(ask(json!({ "limit": 2, "before": first["next"] })));
    assert!(rest["next"].is_null());
    let mut paged = first["matches"].as_array().unwrap().clone();
    paged.extend(rest["matches"].as_array().unwrap().clone());
    assert_eq!(json!(paged), all["matches"]);

    let none = r.ok(ask(json!({ "query": "没说过的话" })));
    assert_eq!(none["matches"], json!([]));
    assert_eq!(r.ok(ask(json!({ "query": "  " })))["matches"], json!([]));
    r.error(ask(json!({ "query": "x".repeat(201) })));
    r.error(ask(json!({ "before": "not a cursor" })));

    // Its space put aside: a phone does not find it either.
    h.call(Request::Edit {
        request: None,
        edit: Edit::AddSpace(Space {
            id: "other".into(),
            name: "Other".into(),
            cwd: "/bin".into(),
        }),
    })
    .unwrap();
    h.call(Request::Edit {
        request: None,
        edit: Edit::SetSpaceQuiet {
            id: "s".into(),
            quiet: true,
        },
    })
    .unwrap();
    assert_eq!(r.ok(ask(json!({})))["matches"], json!([]));
}
