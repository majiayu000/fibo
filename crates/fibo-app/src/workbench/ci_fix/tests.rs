use super::*;
use fibo_core::pr_status::Checks;

pub(super) fn failing(url: &str) -> PrStatus {
    PrStatus {
        number: 611,
        url: "https://github.com/o/r/pull/611".into(),
        state: PrState::Open,
        checks: Checks {
            passed: 1,
            failed: 1,
            pending: 0,
        },
        failing: vec![FailedCheck {
            name: "CI / test".into(),
            url: url.into(),
        }],
    }
}

fn session<'a>(w: &'a Workspace, id: &str) -> &'a AgentSession {
    w.agent_sessions.iter().find(|s| s.id == id).unwrap()
}

#[test]
fn only_a_live_session_that_is_not_asking_you_can_be_told_to_fix_checks() {
    let w = fibo_core::sample::every_state();
    let pr = failing("https://github.com/o/r/1");
    let mut seen = [0; 3];
    for s in &w.agent_sessions {
        let live = live_terminal(&w, s);
        match target(&w, s, &pr).expect("a failed check always answers something") {
            Ok((terminal, to, phase)) => {
                assert_eq!(live.map(|t| &t.id), Some(&terminal));
                assert_eq!(to.session, s.id);
                assert_eq!(to.turn, w.current_turn(&s.id).unwrap_or_default());
                assert_ne!(phase, Phase::Waiting);
                seen[0] += 1;
            }
            Err(_) if live.is_none() => seen[1] += 1,
            Err(_) => {
                assert_eq!(status_of(&w, s).phase(), Phase::Waiting, "{}", s.id);
                seen[2] += 1;
            }
        }
    }
    assert!(seen.iter().all(|n| *n > 0), "{seen:?}");

    let s = session(&w, "running");
    for state in [PrState::Merged, PrState::Closed] {
        let done = PrStatus {
            state,
            ..pr.clone()
        };
        assert!(target(&w, s, &done).is_none());
    }
    let mut passed = pr.clone();
    passed.checks.failed = 0;
    assert!(target(&w, s, &passed).is_none());
    // A host that only counts would also not know the request.
    let old = PrStatus {
        failing: Vec::new(),
        ..pr
    };
    assert!(target(&w, s, &old).unwrap().is_err());
}

#[test]
fn a_send_carries_the_shown_text_and_target_under_one_receipt() {
    let offer = Offer {
        socket: PathBuf::from("owner.sock"),
        instance: "owner".into(),
        terminal: "pty".into(),
        target: ControlTarget {
            session: "shown".into(),
            turn: "first".into(),
        },
        queued: false,
        to: "shown".into(),
        text: "the text on screen".into(),
        pr: Arc::new(failing("")),
    };
    let id = RequestId::fresh();
    let Request::Once { request, inner } = offer.request(id.clone()) else {
        panic!("a resend must not type twice");
    };
    assert_eq!(request, id);
    let Request::ControlAgent {
        id,
        target,
        action: AgentControl::Say {
            text,
            idle_input: None,
        },
    } = *inner
    else {
        panic!("{inner:?}");
    };
    assert_eq!((id.as_str(), text.as_str()), ("pty", "the text on screen"));
    assert_eq!(target, offer.target);
}
