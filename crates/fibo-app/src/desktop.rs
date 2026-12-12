//! Event-driven macOS status item and notifications, with a coarse clock for panel ages.
use crate::{connection::RecognitionConnection, ui::theme::Theme as T};
use fibo_core::{
    content::{Content, now, short},
    hook::Event,
    model::*,
    protocol::*,
    status::{self, Status as State},
};
use futures::{
    StreamExt,
    channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded},
    future::{Either, select},
};
use gpui::{App, AppContext, Global};
use serde_json::json;
use std::{
    ffi::{CStr, c_char},
    path::Path,
    sync::OnceLock,
    time::Duration,
};

#[derive(Default)]
pub struct Status(pub String);
impl Global for Status {}
const MENUBAR_FAILED: &str = tk!("菜单栏连接失败：");
/// The route the panel's 查看诊断 sends; session ids never take this form.
pub const DIAGNOSTICS: &str = "diagnostics:";
pub enum NativeEvent {
    Route(String),
    AllowNotification(String),
}
/// The terminal in the focused pane of the active window, if any.
#[derive(Default)]
pub struct Watching(pub Option<String>);
impl Global for Watching {}
static EVENTS: OnceLock<UnboundedSender<NativeEvent>> = OnceLock::new();
/// The menu bar, notifications and Dock. macOS has them through AppKit; elsewhere they do not
/// exist yet, and the window does not depend on them.
#[cfg_attr(target_os = "macos", path = "desktop_macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "desktop_other.rs")]
mod native;
#[cfg(feature = "visual-test")]
pub use native::snapshot;
pub use native::{mark_menus, request_attention, route_applied, set_dock_icon, show};
extern "C" fn route(value: *const c_char) {
    event(value, NativeEvent::Route);
}
extern "C" fn approval(value: *const c_char) {
    event(value, NativeEvent::AllowNotification);
}
fn event(value: *const c_char, convert: fn(String) -> NativeEvent) {
    if value.is_null() {
        return;
    }
    // Native strings live through the callback; copy before returning to AppKit.
    let value = unsafe { CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned();
    if let Some(tx) = EVENTS.get() {
        let _ = tx.unbounded_send(convert(value));
    }
}
/// A session's news for a banner: its dedupe key, the state, and its content for `body`.
/// Waiting and failed sessions call you; a finished turn (Review) gets a banner too, but
/// no sound: it does not block anything.
fn fact<'a>(w: &'a Workspace, s: &AgentSession) -> Option<(String, State, &'a Content)> {
    let c = w.content.get(&s.id)?;
    // Banners follow the one count of 要你处理: nothing the window would not list.
    if !status::needs_you(w, s, now()) {
        return None;
    }
    let group = status::of(w, s, now());
    // One dialog is one event however many signals report it or refine its text; an error
    // is keyed by its text; a finished turn by the turn (`Content::event_key`). The line
    // under the title is not part of it: `body` works it out only for a banner that goes up.
    let event = match group {
        State::Waiting => Event::Waiting,
        State::Error => Event::Error,
        State::Review => Event::Done,
        _ => return None,
    };
    Some((c.event_key(event), group, c))
}
/// The line under a banner's title.
fn body(c: &Content, group: State) -> String {
    match group {
        State::Waiting => c.waiting.clone(),
        State::Error => c.error.clone(),
        _ => c.headline(),
    }
}
/// The banner's title, as the landing page shows it: who and what, e.g.
/// "Claude Code is ready for review".
fn banner_title(agent: &str, group: State) -> String {
    match group {
        State::Waiting => t!("{agent} 有话问你", agent),
        State::Error => t!("{agent} 中途报错", agent),
        _ => t!("{agent} 这轮好了，请你过目", agent),
    }
}
/// A banner to post: session, dedupe key, title, body, and whether it may sound.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) struct Banner {
    pub session: String,
    pub key: String,
    pub title: String,
    pub body: String,
    pub urgent: bool,
    pub approval: bool,
}
fn entered(before: &Workspace, after: &Workspace, watching: Option<&str>) -> Vec<Banner> {
    let (notify, sound) = (after.settings.notifications, after.settings.sound);
    if !notify && !sound {
        return vec![];
    }
    let before_by_id: rustc_hash::FxHashMap<&str, &AgentSession> = before
        .agent_sessions
        .iter()
        .map(|s| (s.id.as_str(), &**s))
        .collect();
    after
        .agent_sessions
        .iter()
        .filter(|s| s.managed() && (watching.is_none() || s.terminal.as_deref() != watching))
        // Taking a space back is not news: what waited there comes back as counts, without
        // a burst of banners; its next new fact is a banner again.
        .filter(|s| !before.session_quiet(s))
        .filter_map(|s| {
            let (key, group, c) = fact(after, s)?;
            // The sound alone only speaks for what blocks the Agent.
            if !notify && !group.blocked() {
                return None;
            }
            let old = before_by_id
                .get(s.id.as_str())
                .and_then(|s| fact(before, s));
            if old.as_ref().is_some_and(|(old, ..)| old == &key) {
                return None;
            }
            // Name the project first: several panes often run the same kind of task.
            let detail = match short(&body(c, group), 180) {
                d if d.is_empty() => short(&after.session_title(s), 72),
                d => d,
            };
            let body = match space_name(after, s) {
                Some(space) => format!("{space} · {detail}"),
                None => detail,
            };
            Some(Banner {
                session: s.id.clone(),
                key,
                title: banner_title(s.runtime.name(), group),
                body,
                urgent: group.blocked(),
                approval: group == State::Waiting
                    && (c.permission_prompt || !c.approval.is_empty()),
            })
        })
        .collect()
}
/// Sessions that needed you and no longer do: answered here or in the terminal, or gone.
/// Their banner would otherwise sit in Notification Center asking for what is done.
fn left(before: &Workspace, after: &Workspace) -> Vec<String> {
    let after_by_id: rustc_hash::FxHashMap<&str, &AgentSession> = after
        .agent_sessions
        .iter()
        .map(|s| (s.id.as_str(), &**s))
        .collect();
    before
        .agent_sessions
        .iter()
        .filter(|s| fact(before, s).is_some())
        .filter(|s| {
            after_by_id
                .get(s.id.as_str())
                .is_none_or(|a| fact(after, a).is_none())
        })
        .map(|s| s.id.clone())
        .collect()
}
/// The project a session's terminal belongs to, as notifications and the panel name it.
fn space_name(w: &Workspace, s: &AgentSession) -> Option<String> {
    w.terminals
        .iter()
        .find(|t| Some(&t.id) == s.terminal.as_ref())
        .and_then(|t| w.spaces.iter().find(|p| p.id == t.space))
        .map(|p| p.name.clone())
}
/// What the menu bar knows about its own link to the host: the panel says when its
/// numbers stopped being live instead of showing old ones as current.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Link {
    phase: RecognitionPhase,
    /// The last refresh's failure, while the host cannot be reached.
    error: Option<String>,
    /// When the current state began: connected since, or, while the host cannot be
    /// reached, the last time the panel's workspace was fresh.
    since: u64,
}
impl Link {
    fn fresh(phase: RecognitionPhase) -> Self {
        Self {
            phase,
            error: None,
            since: now(),
        }
    }
    fn phase(&self) -> &'static str {
        match (&self.error, self.phase) {
            (None, RecognitionPhase::Starting) => "starting",
            (None, _) => "healthy",
            (Some(_), RecognitionPhase::Recovering) => "recovering",
            (Some(_), _) => "interrupted",
        }
    }
}
/// `13:04`, the minute the panel's data dates from.
fn minute(at: u64) -> String {
    let mut clock = crate::model::time::clock(at);
    clock.truncate(5);
    clock
}
/// Rows the panel lists; the rest are counted under them.
const SHOWN: usize = 5;
fn panel(w: &Workspace, link: &Link) -> String {
    panel_at(w, link, now())
}

fn panel_at(w: &Workspace, link: &Link, at: u64) -> String {
    let mut rows = Vec::new();
    let mut review = 0;
    let mut running = 0;
    let mut stale = 0;
    let mut waiting = 0;
    let mut errors = 0;
    for s in &w.agent_sessions {
        let Some(c) = w.content.get(&s.id) else {
            continue;
        };
        if c.hidden_for(s).is_some() || w.session_quiet(s) {
            continue;
        }
        let group = status::of(w, s, at);
        let attention = status::needs_you(w, s, at);
        // Waiting or failed but not yours to answer (outside Fibo, put off, closed
        // tab): counted nowhere, as the window does.
        if group.needs_you() && !attention {
            continue;
        }
        match group {
            State::Review => review += 1,
            g if g.moving() => running += 1,
            State::Stale => stale += 1,
            State::Waiting => waiting += 1,
            State::Error => errors += 1,
            _ => (),
        };
        if attention {
            let meta = match space_name(w, s) {
                Some(space) => format!("{space} · {}", s.runtime.name()),
                None => s.runtime.name().to_owned(),
            };
            let waits = group == State::Waiting;
            let kind = match group {
                State::Waiting => "wait",
                State::Error => "error",
                _ => "review",
            };
            let summary = match group {
                State::Waiting => c.waiting.clone(),
                State::Error => c.error.clone(),
                _ => c.headline(),
            };
            rows.push((
                // Asking first, then failed, then finished; newest first within each.
                (
                    !waits,
                    group != State::Error,
                    std::cmp::Reverse(w.session_updated(s)),
                ),
                json!({
                    "id": s.id,
                    "title": short(&w.session_title(s), 24),
                    "summary": short(&summary, 40),
                    "age": crate::model::time::age_at(w.session_updated(s), at),
                    "kind": kind,
                    "meta": meta,
                }),
            ));
        }
    }
    // Waiting first, then the newest.
    rows.sort_by_key(|r| r.0);
    let total = rows.len();
    let offline = link.error.is_some();
    let stopped = minute(link.since);
    let (heading, when) = if offline {
        (
            t!("连不上后台").to_owned(),
            t!("数据停在 {stopped}", stopped),
        )
    } else if total == 0 {
        (
            t!("没有{needs}的", needs = status::needs_you_word()),
            t!("刚刚更新").to_owned(),
        )
    } else {
        (
            t!("{total} 项{needs}", total, needs = status::needs_you_word()),
            t!("刚刚更新").to_owned(),
        )
    };
    let (section, section_note) = if offline {
        (
            t!(
                "{stopped} 时{needs}",
                stopped,
                needs = status::needs_you_word()
            ),
            t!("可能已经变了"),
        )
    } else {
        (status::needs_you_word().to_owned(), t!("等你在前，按时间"))
    };
    // The empty view says what happens next instead of leaving a blank.
    let empty = (!offline && total == 0).then(|| {
        // Whole sentences: who stops and what happens then, in each language's order.
        let title = match (running > 0, w.settings.notifications, w.settings.sound) {
            (true, true, _) => t!(
                "{state}的 {running} 个停下来要你时，会发系统通知",
                running,
                state = State::Running.label()
            ),
            (true, false, true) => t!(
                "{state}的 {running} 个停下来要你时，会响提示音",
                running,
                state = State::Running.label()
            ),
            (true, false, false) => t!(
                "{state}的 {running} 个停下来要你时，会出现在这里",
                running,
                state = State::Running.label()
            ),
            (false, true, _) => t!("有 Agent 停下来要你时，会发系统通知").to_owned(),
            (false, false, true) => t!("有 Agent 停下来要你时，会响提示音").to_owned(),
            (false, false, false) => t!("有 Agent 停下来要你时，会出现在这里").to_owned(),
        };
        let note = match (w.settings.notifications, w.settings.sound) {
            (true, _) => t!("通知已开 · 你正看着的画面不会再弹"),
            (false, true) => t!("系统通知没开 · 在设置的通知页打开"),
            (false, false) => t!("通知没开 · 在设置的通知页打开"),
        };
        json!({"title": title, "note": note})
    });
    let (foot, foot_count, foot_note) = if offline {
        (t!("重连后自动刷新"), None, t!("通知暂停"))
    } else {
        (State::Stale.label(), Some(stale), t!("外部会话在鸟瞰里看"))
    };
    json!({
        "badge": if offline || total == 0 { String::new() } else { total.to_string() },
        "heading": heading,
        "when": when,
        "needs": total,
        "counts": {
            "waiting": waiting, "errors": errors, "review": review,
            "running": running, "stale": stale,
        },
        // The words come from the one table every surface uses (`Status::label`).
        "labels": {
            "waiting": State::Waiting.short_label(), "errors": State::Error.short_label(),
            "review": State::Review.short_label(), "running": State::Running.short_label(),
        },
        // The panel's own words, in the window's language.
        "words": {
            "open": t!("打开工作台"), "open_approval": t!("打开"),
            "allow_approval": t!("允许一次"), "copy_error": t!("复制错误"),
            "diagnostics": t!("查看诊断"), "reconnecting": t!("正在重连"),
            "offline": t!("连不上后台，正在重连："), "more": t!("还有 %ld 项"),
            "offline_tip": t!("Fibo · 连不上后台"),
        },
        "section": section,
        "section_note": section_note,
        "rows": rows.into_iter().take(SHOWN).map(|r| r.1).collect::<Vec<_>>(),
        "more": total.saturating_sub(SHOWN),
        "empty": empty,
        "foot": foot,
        "foot_count": foot_count,
        "foot_note": foot_note,
        "notifications": w.settings.notifications,
        // The subscription retries on its own and does not count its attempts.
        "connection": {"phase": link.phase(), "error": link.error, "since": link.since},
        "tokens": {
            "width": T::MENUBAR_WIDTH, "height": T::MENUBAR_HEIGHT, "gap": T::S12,
            "font": T::BODY_SIZE, "title": T::MENU_TITLE, "count": T::MENU_COUNT,
            "small": T::SMALL, "meta": T::META, "chip": T::CHIP_SIZE,
            "button": T::MENU_BUTTON, "radius": T::S8,
            "light": T::menu_light(), "dark": T::menu_dark(),
        },
    })
    .to_string()
}
/// Whether a status makes the panel refresh, and from how new a workspace: `None` keeps
/// what it shows. Older or equal revisions are statuses that queued behind a refresh.
/// After a dropped link or a failed refresh (`unsure`) the host may be a new one that
/// counts from lower, so only the host itself answers (`Some(None)`); otherwise one the
/// window already fetched at that revision serves (`Some(Some(revision))`, `Feed`).
fn wanted(status: u64, have: u64, ready: bool, unsure: bool) -> Option<Option<u64>> {
    match (unsure, ready && status <= have) {
        (true, _) => Some(None),
        (false, true) => None,
        (false, false) => Some(Some(status)),
    }
}
/// Whether a status update with no workspace change still changes the panel's connection state.
fn link_changed(before: &Link, after: &Link) -> bool {
    before.phase() != after.phase() || before.error != after.error || before.since != after.since
}
// Age labels are minute-grained, and the live host still publishes state deadlines.
const PANEL_CLOCK_REFRESH: Duration = Duration::from_secs(60);

pub fn start(socket: &Path, initial: Workspace, cx: &mut App) -> UnboundedReceiver<NativeEvent> {
    let (tx, events) = unbounded();
    let _ = EVENTS.set(tx);
    cx.set_global(Status::default());
    // All AppKit entry points run on the GPUI/main thread.
    native::install(route, approval);
    let initial_link = Link::fresh(RecognitionPhase::Starting);
    let initial_panel = panel(&initial, &initial_link);
    native::update(&initial_panel);
    let (status_tx, mut status_rx) = unbounded();
    let connection = RecognitionConnection::new(socket, status_tx);
    let socket = socket.to_owned();
    cx.spawn(async move |cx| {
        let _connection = connection;
        let mut before = std::sync::Arc::new(initial);
        let mut ready = false;
        let mut link = initial_link;
        let mut previous_panel = initial_panel;
        let mut fresh = now();
        // The window's refreshes of the same host: one fetch serves both, and only what
        // changed since the last one comes over.
        let mut feed = crate::host::feed::Feed::of(&socket, None);
        let mut relinked = false;
        let mut clock = None;
        loop {
            let status = if native::HAS_STATUS_ITEM && !before.agent_sessions.is_empty() {
                // Poll the clock first when both inputs are ready: recognition traffic
                // on an unchanged workspace must not postpone the age refresh.
                let pulse = clock.get_or_insert_with(|| {
                    Box::pin(cx.background_executor().timer(PANEL_CLOCK_REFRESH))
                });
                match select(pulse.as_mut(), status_rx.next()).await {
                    Either::Left(((), _)) => {
                        let bg_before = before.clone();
                        let bg_link = link.clone();
                        let value = cx
                            .background_spawn(async move { panel(&bg_before, &bg_link) })
                            .await;
                        if previous_panel != value {
                            cx.update(|_| native::update(&value));
                            previous_panel = value;
                        }
                        clock = None;
                        continue;
                    }
                    Either::Right((status, _)) => status,
                }
            } else {
                clock = None;
                status_rx.next().await
            };
            let Some(status) = status else {
                break;
            };
            use crate::connection::StatusLink;
            let lost = matches!(status, StatusLink::Lost(_));
            if let StatusLink::Status { instance, .. } = &status
                && feed.instance() != Some(instance)
            {
                feed = crate::host::feed::Feed::of(&socket, Some(instance));
                ready = false;
            }
            let status: RecognitionStatus = crate::connection::StatusLink::into_status(status);
            let prev_link = link.clone();
            link.phase = status.phase;
            relinked |= lost;
            let want = wanted(
                status.workspace_revision,
                before.revision,
                ready,
                link.error.is_some() || relinked,
            );
            // Most statuses are recognition news on an unchanged workspace: skip the full
            // session scan & JSON serialization unless the rendered link state changed.
            let Some(at_least) = want else {
                if link_changed(&prev_link, &link) {
                    let bg_before = before.clone();
                    let bg_link = link.clone();
                    let value = cx
                        .background_spawn(async move { panel(&bg_before, &bg_link) })
                        .await;
                    if previous_panel != value {
                        cx.update(|_| native::update(&value));
                        previous_panel = value;
                    }
                }
                continue;
            };
            let brief = crate::host::brief::Understood::of(&status);
            let feed_read = feed.clone();
            let result = cx
                .background_spawn(async move { feed_read.workspace(brief, at_least) })
                .await;
            // The first refresh after the link came back is the new host's.
            relinked = lost || (relinked && result.is_err());
            if let Err(e) = &result {
                // Keep the last numbers on screen, marked with the minute they date from.
                if link.error.is_none() {
                    link.since = fresh;
                }
                link.error = Some(e.to_string());
                let bg_before = before.clone();
                let bg_link = link.clone();
                let value = cx
                    .background_spawn(async move { panel(&bg_before, &bg_link) })
                    .await;
                if previous_panel != value {
                    cx.update(|_| native::update(&value));
                    previous_panel = value;
                }
            }
            let after = match result {
                Ok(Reply::Workspace(w)) => {
                    // A host restart breaks one refresh; clear its note once the next one works.
                    cx.update(|cx| {
                        if cx
                            .global::<Status>()
                            .0
                            .starts_with(fibo_core::i18n::text(MENUBAR_FAILED))
                        {
                            cx.set_global(Status::default());
                        }
                    });
                    std::sync::Arc::new(w)
                }
                Err(e) => {
                    cx.update(|cx| {
                        cx.set_global(Status(format!(
                            "{}{e}",
                            fibo_core::i18n::text(MENUBAR_FAILED)
                        )))
                    });
                    continue;
                }
                _ => continue,
            };
            fresh = now();
            if link.error.take().is_some() {
                link.since = fresh;
            }
            let watching = if ready {
                cx.update(|cx| cx.try_global::<Watching>().and_then(|w| w.0.clone()))
            } else {
                None
            };
            // Offload the 2000-session panel scan, JSON serialization, and banner diffing
            // off the GPUI main thread; commit only the finished AppKit updates here.
            let bg_before = before.clone();
            let bg_after = after.clone();
            let bg_link = link.clone();
            let (value, withdrawn, banners) = cx
                .background_spawn(async move {
                    let value = panel(&bg_after, &bg_link);
                    let (withdrawn, banners) = if ready {
                        (
                            left(&bg_before, &bg_after),
                            entered(&bg_before, &bg_after, watching.as_deref()),
                        )
                    } else {
                        (Vec::new(), Vec::new())
                    };
                    (value, withdrawn, banners)
                })
                .await;
            if previous_panel != value {
                cx.update(|_| native::update(&value));
                previous_panel = value;
            }
            if !before.settings.notifications && after.settings.notifications {
                cx.update(|_| native::notifications_enable());
            }
            if ready {
                for session in withdrawn {
                    cx.update(|_| native::withdraw(&session));
                }
                for banner in banners {
                    let Banner {
                        session,
                        key,
                        title,
                        body,
                        urgent,
                        approval,
                    } = banner;
                    let request_action = native::APPROVAL_ACTION && approval;
                    let socket_claim = socket.clone();
                    let claim_session = session.clone();
                    match cx
                        .background_spawn(async move {
                            rpc(
                                &socket_claim,
                                &Request::ClaimNotification {
                                    session: claim_session,
                                    key,
                                    approval: request_action,
                                },
                            )
                        })
                        .await
                    {
                        Ok(Reply::NotificationClaimed(true)) => {
                            let settings = &after.settings;
                            cx.update(|_| {
                                if settings.notifications {
                                    native::notify(
                                        &session,
                                        &title,
                                        &body,
                                        settings.sound && urgent,
                                        approval,
                                        None,
                                    );
                                } else {
                                    native::play_sound();
                                }
                            });
                        }
                        Ok(Reply::ApprovalNotification { token, subject }) if request_action => {
                            cx.update(|_| {
                                native::notify(
                                    &session,
                                    &title,
                                    &subject,
                                    after.settings.sound && urgent,
                                    true,
                                    Some(&token),
                                );
                            });
                        }
                        Err(e) => {
                            cx.update(|cx| cx.set_global(Status(t!("通知去重记录失败：{e}", e))));
                        }
                        _ => (),
                    }
                }
            }
            ready |= status.phase == RecognitionPhase::Healthy;
            before = after;
        }
    })
    .detach();
    events
}
#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;

#[cfg(test)]
mod link_change_tests {
    use super::*;

    #[test]
    fn unchanged_link_skips_panel_recomputation_when_workspace_did_not_change() {
        let a = Link {
            phase: RecognitionPhase::Healthy,
            error: None,
            since: 100,
        };
        let b = a.clone();
        assert!(!link_changed(&a, &b));
        let starting = Link {
            phase: RecognitionPhase::Starting,
            ..a.clone()
        };
        assert!(link_changed(&starting, &a));
        let errored = Link {
            error: Some("lost".into()),
            ..a.clone()
        };
        assert!(link_changed(&a, &errored));
    }
}
