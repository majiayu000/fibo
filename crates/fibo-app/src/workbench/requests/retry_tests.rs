use super::*;

#[test]
fn a_queued_retry_consumes_its_own_notice_only() {
    let id = RequestId::fresh();
    let retry = ("lost".into(), Retry::Save(id.clone()));
    let request = |id| Request::Edit {
        request: Some(id),
        edit: Edit::AddTask(Task {
            id: "task".into(),
            space: "home".into(),
            title: "title".into(),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Claude,
        }),
    };
    assert!(queued_save_retry(
        &request(id.clone()),
        Some("lost"),
        Some(&retry)
    ));
    assert!(!queued_save_retry(
        &request(id),
        Some("new error"),
        Some(&retry)
    ));
    assert!(!queued_save_retry(
        &request(RequestId::fresh()),
        Some("lost"),
        Some(&retry)
    ));
}

#[test]
fn a_confirmed_write_reports_a_read_failure_without_becoming_retryable() {
    let request = Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::SetSetting(Setting::Sound {
            seen: false,
            value: true,
        }),
    };
    let receipt = Receipt::new(
        &request,
        &Settled::Confirmed(Reply::Ok),
        false,
        SystemTime::now(),
    )
    .refreshed(Some("refresh failed"));
    assert!(receipt.error.is_none());
    assert!(!receipt.can_retry(&request));
    assert!(!receipt.belongs_to(&hosts::Hosts::default()));
    assert!(
        receipt
            .message()
            .is_some_and(|s| s.contains("refresh failed"))
    );
}

#[test]
fn ordinary_and_board_retries_keep_the_first_possible_delivery_through_queueing() {
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let mut store = Store::new("/nonexistent/retries.sock".into(), tx);
    let edit = Edit::SetTaskOutcome {
        id: "task".into(),
        seen: Some(Outcome::Open),
        outcome: Outcome::Completed,
    };
    let requests = [
        Request::Edit {
            request: Some(RequestId::fresh()),
            edit: edit.clone(),
        },
        Request::DecideOutcome {
            request: Some(RequestId::fresh()),
            version: "original".into(),
            edit,
        },
    ];
    let now = SystemTime::now();
    let old = now - Duration::from_secs(REQUEST_KEPT_SECS);
    for request in requests {
        for (sent, start, allowed) in [
            (false, old, true),
            (true, now, true),
            (true, old, false),
            (true, old + PATIENCE, false),
            // A backwards clock cannot prove the Host still has the receipt.
            (true, now + Duration::from_secs(60), false),
        ] {
            let lost = Settled::Unknown {
                sent,
                error: std::io::Error::other("wire"),
            };
            let receipt = Receipt::new(&request, &lost, false, start);
            assert_eq!(receipt.sent_at, sent.then_some(start));
            assert_eq!(receipt.retry_in_time(), allowed);
            assert_eq!(receipt.can_retry(&request), allowed);
            store.begin_busy(None);
            store.hold(request.clone(), receipt.sent_at);
            assert!(store.next_queued().is_none());
            store.end_busy();
            let (_, since) = store.next_queued().unwrap();
            assert_eq!(since, sent.then_some(start));
            assert_eq!(!expired(since), allowed);
        }
    }
}
