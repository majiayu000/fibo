//! MOORING_REMOTE_SEARCH_EVIDENCE: ⌘P on this machine finds a saved message that only
//! another machine in this window has (scripts/remote-search-evidence.sh: machine `far`,
//! reached through a fake ssh, holds a Codex log with the words; this machine has none).
//! The match is listed under 其他电脑的聊天正文 with far's name; ↵ on it draws far and
//! opens the message in far's own palette.
use super::*;

pub(super) fn start(
    handle: Option<WindowHandle<workbench::Workbench>>,
    evidence: Option<PathBuf>,
    cx: &mut App,
) -> bool {
    let (Some(handle), Some(directory)) = (handle, evidence) else {
        return false;
    };
    let Ok(query) = std::env::var("MOORING_REMOTE_SEARCH_EVIDENCE") else {
        return false;
    };
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let wait = move |ms| executor.timer(Duration::from_millis(ms));
        std::fs::create_dir_all(&directory).unwrap();
        let shoot = |name: &str, cx: &mut gpui::AsyncApp| {
            cx.update_window(handle.into(), |_, window, app| {
                window.refresh();
                window.draw(app).clear(app);
                window
                    .render_to_image()
                    .unwrap()
                    .save(directory.join(name))
                    .unwrap();
            })
            .unwrap();
        };
        let host = "far";
        let mut online = false;
        for _ in 0..240 {
            wait(250).await;
            online = handle
                .update(cx, |v, _, _| {
                    v.visual_machine_rows(host)
                        .is_some_and(|(online, _)| online)
                })
                .unwrap();
            if online {
                break;
            }
        }
        eprintln!("remote search: {host} online {online}");
        assert!(online, "{host} was not reached as the window opened");
        handle
            .update(cx, |v, _, cx| v.visual_close_first_run(cx))
            .unwrap();
        // far reads its log in the background; ask again until it has the words.
        let mut hits = Vec::new();
        for _ in 0..60 {
            handle
                .update(cx, |v, window, cx| v.visual_search(&query, window, cx))
                .unwrap();
            for _ in 0..10 {
                wait(250).await;
                hits = handle
                    .update(cx, |v, _, cx| v.visual_remote_message_hits(cx))
                    .unwrap();
                if !hits.is_empty() {
                    break;
                }
            }
            if !hits.is_empty() {
                break;
            }
        }
        eprintln!("remote search: hits {hits:?}");
        assert!(
            hits.iter()
                .any(|(h, text)| h == host && text.contains(&query)),
            "⌘P here did not list {host}'s message: {hits:?}"
        );
        let local = handle
            .update(cx, |v, _, _| v.visual_message_page())
            .unwrap();
        assert!(
            local.is_none_or(|(_, n)| n == 0),
            "this machine has no such message, yet its own section lists {local:?}"
        );
        wait(400).await;
        shoot("remote-search-1-listed.png", cx);
        handle
            .update(cx, |v, window, cx| {
                v.visual_open_first_remote_hit(window, cx)
            })
            .unwrap();
        let far = handle
            .update(cx, |v, _, _| v.visual_host_view(host))
            .unwrap()
            .expect("far's view");
        let mut opened = None;
        for _ in 0..80 {
            wait(250).await;
            opened = far.read_with(cx, |w, _| w.visual_opened_search_message());
            if opened.is_some() {
                break;
            }
        }
        let shown = handle.update(cx, |v, _, _| v.visual_hosts()).unwrap();
        assert_eq!(shown.0.as_deref(), Some(host), "↵ did not draw {host}");
        let opened = opened.expect("far's palette did not open the message");
        assert!(
            opened.contains(&query),
            "far opened another message: {opened}"
        );
        wait(400).await;
        shoot("remote-search-2-opened.png", cx);
        eprintln!(
            "remote search PASS: {} hit(s) from {host}, opened there",
            hits.len()
        );
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}
