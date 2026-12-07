//! A session's branch's pull request and checks (#602), shown beside its branch on the board
//! card and in its drawer. Asked of the host only while the setting is on and a card or
//! drawer that shows it is drawn, at most once a minute per folder; the host runs `gh` off
//! the window's threads, and each frame only reads what came back.
use super::*;
use crate::ui::tone::Tone;
use fibo_core::pr_status::{PrState, PrStatus, Verdict};
use std::sync::Arc;

/// Each folder's pull request with when it was asked.
type Prs = HashMap<String, (std::time::Instant, Option<Arc<PrStatus>>)>;
static PRS: std::sync::LazyLock<std::sync::Mutex<Prs>> = std::sync::LazyLock::new(Default::default);
/// How long an answer stands before a card that is still drawn asks again.
const PR_TTL: Duration = Duration::from_secs(60);

/// The cached answer for `dir`, and whether to ask again (none yet, or older than `PR_TTL`).
/// Asking marks the entry as asked now, so the redraws before the answer do not ask again;
/// a caller that `can_ask` no more only reads.
fn take(dir: &str, can_ask: bool) -> (Option<Arc<PrStatus>>, bool) {
    let Ok(mut map) = PRS.lock() else {
        return (None, false);
    };
    let old = match map.get(dir) {
        Some((at, pr)) if !can_ask || at.elapsed() < PR_TTL => return (pr.clone(), false),
        None if !can_ask => return (None, false),
        Some((_, pr)) => pr.clone(),
        None => None,
    };
    map.insert(dir.to_owned(), (std::time::Instant::now(), old.clone()));
    (old, true)
}

/// Keeps the host's answer; whether it differs from what was shown.
fn land(dir: String, reply: std::io::Result<Reply>) -> bool {
    let pr = match reply {
        Ok(Reply::PrStatus(pr)) => pr.map(Arc::new),
        _ => None,
    };
    PRS.lock().is_ok_and(|mut map| {
        let before = map.insert(dir, (std::time::Instant::now(), pr.clone()));
        before.and_then(|(_, p)| p) != pr
    })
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
        if session.cwd.is_empty() || !crate::ui::pr_checks::enabled(cx) {
            return None;
        }
        let (old, ask) = take(&session.cwd, true);
        if ask {
            let dir = session.cwd.clone();
            let asked = self.store.send(Request::PrStatus {
                session: session.id.clone(),
            });
            cx.spawn(async move |this, cx| {
                let reply = cx.background_spawn(asked).await;
                if land(dir, reply) {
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
        let pr = (!session.cwd.is_empty() && crate::ui::pr_checks::enabled(cx)).then(|| {
            let asked = self.store.send(Request::PrStatus {
                session: session.id.clone(),
            });
            (session.cwd.clone(), std::cell::RefCell::new(Some(asked)))
        });
        super::diagnostics::tip_lines_more(lines, move |cx| {
            let (dir, asked) = pr.as_ref()?;
            let (old, ask) = take(dir, asked.borrow().is_some());
            if let Some(asked) = asked.borrow_mut().take().filter(|_| ask) {
                let (dir, redraw) = (dir.clone(), redraw.clone());
                let reply = cx.background_spawn(asked);
                cx.spawn(async move |tip, cx| {
                    if land(dir, reply.await) {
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
