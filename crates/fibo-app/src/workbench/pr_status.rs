//! A session's branch's pull request and checks (#602), shown beside its branch on the board
//! card and in its drawer. Asked of the host only while the setting is on and a card or
//! drawer that shows it is drawn, at most once a minute per folder on each host. The host
//! runs `gh` off the window's threads, and each frame only reads what came back.
use super::*;
use crate::ui::tone::Tone;
use fibo_core::pr_status::{PrState, PrStatus, Verdict};
use std::sync::Arc;

/// Each host's cached folders, keyed by the socket that receives the request. The same
/// directory path can name a different checkout on another machine.
type Folders = HashMap<String, (std::time::Instant, Option<Arc<PrStatus>>)>;
/// A forwarded socket can outlive the machine serving it. Retire the old
/// answers together, and ignore replies still in flight from that host.
#[derive(Default)]
struct HostPrs {
    instance: String,
    folders: Folders,
}
type Prs = HashMap<PathBuf, HostPrs>;
static PRS: std::sync::LazyLock<std::sync::Mutex<Prs>> = std::sync::LazyLock::new(Default::default);
/// How long an answer stands before a card that is still drawn asks again.
const PR_TTL: Duration = Duration::from_secs(60);

/// The cached answer for `dir` on `socket`, and whether to ask again.
/// Asking marks the entry as asked now, so the redraws before the answer do not ask again;
/// a caller that `can_ask` no more only reads.
fn take(socket: &Path, instance: &str, dir: &str, can_ask: bool) -> (Option<Arc<PrStatus>>, bool) {
    let Ok(mut map) = PRS.lock() else {
        return (None, false);
    };
    if let Some(host) = map.get(socket)
        && host.instance == instance
        && let Some((at, pr)) = host.folders.get(dir)
        && at.elapsed() < PR_TTL
    {
        return (pr.clone(), false);
    }
    if !can_ask {
        return (None, false);
    }
    let host = map.entry(socket.to_owned()).or_default();
    if host.instance != instance {
        host.instance = instance.to_owned();
        host.folders.clear();
    }
    host.folders
        .insert(dir.to_owned(), (std::time::Instant::now(), None));
    (None, true)
}

/// Keeps the host's answer; whether it differs from what was shown.
fn land(socket: &Path, instance: &str, dir: String, reply: std::io::Result<Reply>) -> bool {
    let pr = match reply {
        Ok(Reply::PrStatus(pr)) => pr.map(Arc::new),
        _ => None,
    };
    PRS.lock().is_ok_and(|mut map| {
        let Some(host) = map.get_mut(socket).filter(|h| h.instance == instance) else {
            return false;
        };
        let before = host
            .folders
            .insert(dir, (std::time::Instant::now(), pr.clone()));
        before.and_then(|(_, p)| p) != pr
    })
}

fn query_instance<'a>(
    store: &'a Store,
    enabled: bool,
    session: &str,
    dir: &str,
) -> Option<&'a str> {
    if !enabled
        || dir.is_empty()
        || session.is_empty()
        || store.link_down()
        || store.reconnecting_workspace()
    {
        return None;
    }
    store.workspace_instance()
}

impl Workbench {
    /// The cached pull request of `session`'s folder; a missing or old entry is asked of the
    /// host in the background and redraws the window only if it changed. Nothing while the
    /// setting is off.
    pub(in crate::workbench) fn pr_status(
        &self,
        session: &AgentSession,
        cx: &Context<Self>,
    ) -> Option<Arc<PrStatus>> {
        self.pr_for_card(&session.id, &session.cwd, cx)
    }

    /// `self` is always the session's owning workbench. On a mixed board `cx`
    /// belongs to the window displaying the card and needing the redraw.
    pub(in crate::workbench) fn pr_for_card(
        &self,
        session: &str,
        dir: &str,
        cx: &Context<Self>,
    ) -> Option<Arc<PrStatus>> {
        let instance =
            query_instance(&self.store, crate::ui::pr_checks::enabled(cx), session, dir)?;
        let socket = self.store.socket();
        let (old, ask) = take(socket, instance, dir, true);
        if ask {
            let socket = socket.to_owned();
            let instance = instance.to_owned();
            let dir = dir.to_owned();
            let asked = self.store.send(Request::PrStatus {
                session: session.to_owned(),
            });
            cx.spawn(async move |this, cx| {
                let reply = cx.background_spawn(asked).await;
                if land(&socket, &instance, dir, reply) {
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
        }
        old
    }

    /// A sidebar row's hover card with a PR line: the cache is read, and the host asked,
    /// only when the card shows, so a redraw of the sidebar costs nothing more. `self` owns
    /// the session (its store reaches that machine's host); `redraw` is the window's.
    pub(in crate::workbench) fn session_hover_tip(
        &self,
        session: &AgentSession,
        lines: Vec<super::diagnostics::TipLine>,
        redraw: gpui::WeakEntity<Workbench>,
        cx: &gpui::App,
    ) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
        let pr = query_instance(
            &self.store,
            crate::ui::pr_checks::enabled(cx),
            &session.id,
            &session.cwd,
        )
        .map(|instance| {
            let asked = self.store.send(Request::PrStatus {
                session: session.id.clone(),
            });
            (
                self.store.socket().to_owned(),
                instance.to_owned(),
                session.cwd.clone(),
                std::cell::RefCell::new(Some(asked)),
            )
        });
        super::diagnostics::tip_lines_more(lines, move |cx| {
            let (socket, instance, dir, asked) = pr.as_ref()?;
            // The row may have been cached while the setting was still on.
            if !crate::ui::pr_checks::enabled(cx) {
                return None;
            }
            let (old, ask) = take(socket, instance, dir, asked.borrow().is_some());
            if let Some(asked) = asked.borrow_mut().take().filter(|_| ask) {
                let (socket, dir, redraw) = (socket.clone(), dir.clone(), redraw.clone());
                let instance = instance.clone();
                let reply = cx.background_spawn(asked);
                cx.spawn(async move |tip, cx| {
                    if land(&socket, &instance, dir, reply.await) {
                        let _ = tip.update(cx, |_, cx| cx.notify());
                        let _ = redraw.update(cx, |_, cx| cx.notify());
                    }
                })
                .detach();
            }
            let (text, _) = pr_words(old?.as_ref());
            Some(super::diagnostics::TipLine::Labeled("PR".into(), text))
        })
    }
}

/// `#123 ✓` (✗ failed, ○ running): the number and one mark for all its checks, in the mark's tone; a merged or
/// closed pull request says so instead of its checks.
pub(in crate::workbench) fn pr_words(pr: &PrStatus) -> (String, Option<gpui::Hsla>) {
    let (mark, tone) = match (pr.state, pr.checks.verdict()) {
        (PrState::Merged, _) => (t!("已合入"), None),
        (PrState::Closed, _) => (t!("未合入"), None),
        (_, Some(Verdict::Passed)) => ("✓", Some(Tone::Ok)),
        (_, Some(Verdict::Failed)) => ("✗", Some(Tone::Danger)),
        (_, Some(Verdict::Pending)) => ("○", Some(Tone::Warn)),
        (_, None) => ("", None),
    };
    let draft = (pr.state == PrState::Draft).then(|| t!("草稿"));
    let text = [Some(format!("#{}", pr.number).as_str()), draft, Some(mark)]
        .into_iter()
        .flatten()
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (text, tone.map(Tone::dot))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::StatusLink;

    fn pr(number: u64) -> PrStatus {
        PrStatus {
            number,
            url: format!("https://example.test/pull/{number}"),
            state: PrState::Open,
            checks: Default::default(),
            failing: Vec::new(),
        }
    }

    #[test]
    fn a_pr_without_checks_never_claims_that_ci_passed() {
        let mut pull = pr(47);
        assert_eq!(pr_words(&pull), ("#47".into(), None));
        pull.checks.passed = 2;
        assert_eq!(pr_words(&pull), ("#47 ✓".into(), Some(Tone::Ok.dot())));
        pull.checks.pending = 1;
        assert_eq!(pr_words(&pull), ("#47 ○".into(), Some(Tone::Warn.dot())));
        pull.checks.failed = 1;
        assert_eq!(pr_words(&pull), ("#47 ✗".into(), Some(Tone::Danger.dot())));
    }

    #[test]
    fn hosts_with_the_same_directory_query_and_cache_separately() {
        let first = Path::new("pr-cache-first.sock");
        let second = Path::new("pr-cache-second.sock");
        let dir = "/same/checkout";
        for (socket, number) in [(first, 1), (second, 2)] {
            assert_eq!(take(socket, "host", dir, false), (None, false));
            assert_eq!(take(socket, "host", dir, true), (None, true));
            assert_eq!(take(socket, "host", dir, true), (None, false));
            assert!(land(
                socket,
                "host",
                dir.into(),
                Ok(Reply::PrStatus(Some(pr(number))))
            ));
        }
        for (socket, number) in [(first, 1), (second, 2)] {
            assert_eq!(
                take(socket, "host", dir, true),
                (Some(Arc::new(pr(number))), false)
            );
        }
    }

    #[test]
    fn reconnecting_a_different_host_retires_answers_and_in_flight_replies() {
        let socket = Path::new("pr-cache-reused.sock");
        let dir = "/work/project";
        assert_eq!(take(socket, "old", dir, true), (None, true));
        assert!(land(
            socket,
            "old",
            dir.into(),
            Ok(Reply::PrStatus(Some(pr(3))))
        ));
        assert_eq!(take(socket, "old", "/work/other", true), (None, true));
        assert_eq!(take(socket, "new", dir, true), (None, true));
        assert!(!land(
            socket,
            "old",
            "/work/other".into(),
            Ok(Reply::PrStatus(Some(pr(4))))
        ));
        assert_eq!(take(socket, "new", "/work/other", false), (None, false));
        assert!(!land(socket, "new", dir.into(), Ok(Reply::PrStatus(None))));
        assert_eq!(take(socket, "new", dir, true), (None, false));
    }

    #[test]
    fn only_an_enabled_connected_workspace_can_request_a_pull_request() {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut store = Store::new(
            std::env::temp_dir().join(format!("pr-offline-{}.sock", std::process::id())),
            tx,
        );
        let lookup = |store: &Store, enabled| {
            query_instance(store, enabled, "session", "/project").map(str::to_owned)
        };
        assert_eq!(lookup(&store, true), None);
        store.take_link(
            StatusLink::Status {
                instance: "active".into(),
                status: Box::new(RecognitionStatus::default()),
            },
            1,
        );
        assert_eq!(lookup(&store, true), None);
        assert!(store.accept_workspace(Some("active"), 1, 1));
        assert_eq!(lookup(&store, false), None);
        assert_eq!(lookup(&store, true), Some("active".into()));
        assert_eq!(query_instance(&store, true, "", "/project"), None);
        assert_eq!(query_instance(&store, true, "session", ""), None);
        store.take_link(StatusLink::Lost("offline".into()), 1);
        assert_eq!(lookup(&store, true), None);
    }
}
