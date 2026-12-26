use super::*;
use crate::machines::{Link, Remote, Spec};
use crate::workbench::tests::{bench, fixture};
use fibo_core::content::{Content, Quote, Turn};
use gpui::{TestAppContext, VisualTestContext};
use std::sync::Arc;

// Both hosts have the same session and terminal ids. Only the far one has this ask.
fn pair(
    cx: &mut VisualTestContext,
    live: bool,
    outcome: Outcome,
) -> (Entity<Workbench>, Entity<Workbench>) {
    let mut ws = fixture();
    ws.outcome_versions = OutcomeVersions::begin("epoch".into());
    let session = &mut ws.agent_sessions[0];
    session.current = live;
    session.terminal = Some(if live { "t0" } else { "t1" }.into());
    session.outcome = Outcome::Open;
    session.updated = now();
    ws.content.insert(
        "history".into(),
        Content {
            interactive: true,
            updated: now(),
            turn: Turn::Completed,
            turn_key: "first".into(),
            asks: vec![Quote {
                text: "far ask".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
        .into(),
    );
    ws.change_outcome("history", outcome, now(), "fixture")
        .unwrap();
    let route = Remote::new(Spec::new("far".into()));
    {
        let mut v = route.view.lock().unwrap();
        v.link = Link::Online;
        v.snapshot = Some(("far".into(), 1));
        let cards = fibo_core::remote_cards::cards(&ws, &Default::default(), now());
        v.board_history = board::remote::board_history(&ws, &cards, now()).into();
        v.terminals = cards;
    }
    let far = bench(cx, "far", ws.clone());
    far.update(cx, |w, _| {
        w.hosts.embedded = true;
        w.nav.space = "space".into();
        w.store.begin_busy(None);
    });
    Arc::make_mut(ws.content.get_mut("history").unwrap()).asks[0].text = "local ask".into();
    let here = bench(cx, "here", ws);
    here.update(cx, |w, cx| {
        w.store.begin_busy(None);
        w.machines.push(route);
        w.hosts.views.push(("far".into(), far.clone()));
        w.go(Navigate::Board, cx);
    });
    (here, far)
}

fn open(w: &mut Workbench, cx: &mut Context<Workbench>) -> Rc<CardMenu> {
    let remote = w.remote_cards(cx, |_| {}).pop().unwrap();
    let card = w.drag_remote_card(&remote, remote.title(), cx).unwrap();
    let target = card.session_target().unwrap();
    w.toggle_card_menu(&card.id, Some((target, card.from)), cx);
    assert!(w.card_menu_for(&target.id, None).is_none());
    w.card_menu_for(&card.id, Some(target)).unwrap().clone()
}

fn choose(
    w: &mut Workbench,
    menu: &Rc<CardMenu>,
    key: &str,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    let (_, _, action) = menu.entries().into_iter().find(|e| e.0 == key).unwrap();
    w.run_card_action(menu, &action, window, cx);
}

fn no_write(w: &mut Workbench) {
    w.end_busy();
    assert!(w.store.next_queued().is_none());
}

#[gpui::test]
fn the_board_counts_a_remote_only_agent_and_names_it_on_its_host(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let (here, far) = pair(cx, true, Outcome::Open);
    let agent = Agent::from_key("FarOnly");
    far.update(cx, |w, _| {
        let path = std::env::temp_dir().join("board-agent/workbench.sock");
        w.host = crate::attach::as_far(&path, || crate::attach::Host::of(&path));
        let choice = |agent, name: &str| fibo_core::agent::AgentChoice {
            agent,
            name: name.into(),
            executable: "there".into(),
            input_hint: vec![],
        };
        w.host.set_agents(vec![
            choice(agent, "Far Agent"),
            choice(Agent::Claude, "Other name"),
        ]);
    });
    here.update(cx, |w, cx| {
        let mut view = crate::sync::lock(&w.machines[0].view);
        let card = view
            .terminals
            .iter_mut()
            .find(|c| c.session.as_deref() == Some("history"))
            .unwrap();
        card.agent = Some("faronly".into());
        let space = card.space.clone();
        drop(view);
        w.overview.agent = Some(agent);
        let mut counted = vec![];
        let cards = w.remote_cards(cx, |agent| counted.push((agent, 1)));
        assert_eq!(cards.len(), 1);
        assert_eq!(
            w.agent_filters(counted, cx),
            [(agent, 1, "Far Agent".into())]
        );
        let named = |w: &Workbench| {
            w.agent_filters(vec![(Agent::Claude, 1)], cx)
                .pop()
                .unwrap()
                .2
        };
        assert_eq!(named(w), Agent::Claude.key());
        w.overview.filter_space = Some(crate::workbench::filters::SpaceFilter::new(
            Some("far"),
            &space,
        ));
        assert_eq!(named(w), "Other name");
    });
}

#[gpui::test]
fn live_and_stopped_cards_save_and_defer_on_the_owner(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    for live in [true, false] {
        let (here, far) = pair(cx, live, Outcome::Open);
        here.update_in(cx, |w, window, cx| {
            w.toggle_card_menu("history", None, cx);
            let local = w.overview.card_menu.clone().unwrap();
            let menu = open(w, cx);
            let keys = |m: &CardMenu| m.entries().into_iter().map(|e| e.0).collect::<Vec<_>>();
            assert_eq!(keys(&menu), keys(&local));
            assert_eq!(
                keys(&menu),
                ["card-save", "card-defer", "card-complete", "card-abandon"]
            );
            // A late handler from the other card cannot consume this menu.
            choose(w, &local, "card-abandon", window, cx);
            choose(w, &menu, "card-save", window, cx);
            assert!(w.overview.card_menu.is_none() && w.board_in_front());
            let menu = open(w, cx);
            choose(w, &menu, "card-defer", window, cx);
            assert_eq!(w.hosts.showing.as_deref(), Some("far"));
            assert!(w.tasks.form.is_none() && w.overview.here.is_none());
            no_write(w);
        });
        far.update(cx, |w, cx| {
            assert_eq!(w.overview.here.as_deref(), Some("history"));
            let form = w.tasks.form.as_ref().unwrap();
            assert!(matches!(
                form.defer,
                Some(forms::DeferTarget::Session { .. })
            ));
            form.fields[0].update(cx, |field, _| field.set_text("after review"));
            w.save_form(false, cx);
            w.end_busy();
            let Request::Edit {
                request: Some(_),
                edit: Edit::SaveSessionTask { session, task },
            } = w.store.next_queued().unwrap().0
            else {
                panic!("expected the owner's save");
            };
            assert_eq!(session, "history");
            assert_eq!(task.space, "space");
            assert_eq!(task.description, "far ask");
            assert!(matches!(w.store.next_queued().unwrap().0,
                Request::DecideOutcome { request: Some(_), version, edit: Edit::SetOutcome {
                    id, seen: Some(seen), outcome: Outcome::Deferred { reason, .. },
                }} if id == "history" && seen.turn == "first" && reason == "after review"
                    && Some(&version) == w.workspace.session_outcome_version("history").as_ref()));
            assert!(w.store.next_queued().is_none());
        });
    }
}

#[gpui::test]
fn board_menu_decision_follows_the_attachment_and_waits_for_its_receipt(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    for (live, initial, key, expected) in [
        (true, Outcome::Open, "card-complete", Outcome::Completed),
        (false, Outcome::Open, "card-abandon", Outcome::Abandoned),
        (false, Outcome::Completed, "card-reopen", Outcome::Open),
    ] {
        let (here, far) = pair(cx, live, initial);
        here.update_in(cx, |w, window, cx| {
            let menu = open(w, cx);
            if key == "card-reopen" {
                assert!(!menu.entries().iter().any(|e| e.0 == "card-complete"));
            }
            w.machines.insert(0, Remote::new(Spec::new("other".into())));
            choose(w, &menu, key, window, cx);
            assert!(w.board_in_front() && w.overview.toast.is_none());
            no_write(w);
        });
        let request = far.update(cx, |w, _| {
            w.end_busy();
            let Request::DecideOutcome {
                request: Some(request),
                version,
                edit:
                    Edit::SetOutcome {
                        id,
                        seen: Some(seen),
                        outcome,
                    },
            } = w.store.next_queued().unwrap().0
            else {
                panic!("expected a versioned decision on the card's host");
            };
            assert_eq!(id, "history");
            assert_eq!(
                seen,
                w.workspace.seen_session(&w.workspace.agent_sessions[0])
            );
            assert_eq!(Some(version), w.workspace.session_outcome_version(&id));
            assert_eq!(outcome, expected);
            assert!(w.store.next_queued().is_none());
            request
        });
        here.update(cx, |w, cx| {
            assert!(w.hosts.outcomes.contains_key(&request));
            let refused = key == "card-abandon";
            w.remote_receipt(
                &requests::Receipt {
                    id: Some(request),
                    applied: (!refused).then(|| "confirmed".into()),
                    error: refused.then(|| "refused".into()),
                    notice: None,
                    unknown: false,
                    sent_at: None,
                },
                cx,
            );
            assert!(w.hosts.outcomes.is_empty());
            let toast = w.overview.toast.as_ref().unwrap();
            assert_eq!(toast.undo.is_some(), !refused);
            assert_eq!(toast.refused, refused);
        });
    }
}

#[gpui::test]
fn a_disconnected_replaced_or_advanced_card_cannot_write(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    for key in ["card-save", "card-defer", "card-abandon"] {
        for change in ["offline", "quiet", "replacement", "restart", "turn"] {
            let (here, far) = pair(cx, true, Outcome::Open);
            here.update_in(cx, |w, window, cx| {
                let menu = open(w, cx);
                match change {
                    "offline" => {
                        w.machines[0].view.lock().unwrap().link = Link::Offline("gone".into())
                    }
                    "quiet" => w.machines[0].view.lock().unwrap().spec.quiet = true,
                    "replacement" => w.machines[0] = Remote::new(Spec::new("far".into())),
                    "restart" => far.update(cx, |r, _| {
                        r.store.observe_instance("new");
                    }),
                    _ => far.update(cx, |r, _| {
                        Arc::make_mut(r.workspace.content.get_mut("history").unwrap()).turn_key =
                            "next".into();
                    }),
                }
                choose(w, &menu, key, window, cx);
                assert!(w.error.is_some() && w.board_in_front(), "{change} {key}");
                assert!(w.hosts.outcomes.is_empty());
                no_write(w);
            });
            far.update(cx, |w, _| {
                assert!(w.tasks.form.is_none());
                no_write(w);
            });
        }
    }
}

#[gpui::test]
fn a_remote_save_refusal_is_visible_on_the_board(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let (here, far) = pair(cx, false, Outcome::Open);
    far.update(cx, |w, _| {
        Arc::make_mut(w.workspace.content.get_mut("history").unwrap())
            .asks
            .clear();
    });
    here.update_in(cx, |w, window, cx| {
        let menu = open(w, cx);
        choose(w, &menu, "card-save", window, cx);
        assert_eq!(
            w.error.as_deref(),
            Some(t!("尾段没有用户原话，不能凭空建立待办"))
        );
        no_write(w);
    });
    far.update(cx, |w, _| no_write(w));
}

#[gpui::test]
fn disconnect_dismisses_the_menu_and_disables_its_old_button(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let (here, far) = pair(cx, false, Outcome::Open);
    here.update_in(cx, |w, window, cx| {
        let menu = open(w, cx);
        let CardMenu::Remote(target, column) = menu.as_ref() else {
            unreachable!()
        };
        w.machines[0].view.lock().unwrap().link = Link::Offline("gone".into());
        w.forget_sidebar_controls("far", cx);
        assert!(w.overview.card_menu.is_none());
        choose(w, &menu, "card-abandon", window, cx);
        w.toggle_card_menu("history", Some((target, *column)), cx);
        assert!(w.overview.card_menu.is_none());
        no_write(w);
    });
    far.update(cx, |w, _| no_write(w));
}
