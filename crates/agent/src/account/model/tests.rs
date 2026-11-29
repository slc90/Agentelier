use super::*;
use crate::{
    account::AccountState,
    codex_oauth::{
        CredentialStore, RefreshError,
        tests::{fixture_credentials, fixture_version},
    },
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Barrier;

const REQUEST: &str = "same request content, settings and model";

#[tokio::test]
async fn concurrent_unauthorized_requests_replay_once_with_the_saved_version() {
    let (_directory, store, agent) = signed_in();
    let initial = required(agent.access_credential().await);
    let updated = fixture_version(1200);
    let exchanges = Arc::new(AtomicUsize::new(0));
    let barrier = Barrier::new(2);
    let send = || async {
        let mut sent = 0;
        let replacement = updated.clone();
        let count = Arc::clone(&exchanges);
        let result = agent
            .send_model_with(
                &REQUEST,
                async |request, access, _| {
                    assert_eq!(*request, REQUEST);
                    assert!(access.identity() == initial.identity());
                    sent += 1;
                    if sent == 1 {
                        assert!(access.token() == initial.token());
                        barrier.wait().await;
                        Err(rejected())
                    } else {
                        assert!(access.token() == updated.access_token());
                        assert_eq!(required(store.load()).as_ref(), Some(&updated));
                        Ok("completed")
                    }
                },
                async |rejected| {
                    agent
                        .access_with(Some(rejected), move |_| async move {
                            count.fetch_add(1, Ordering::SeqCst);
                            Ok(replacement)
                        })
                        .await
                },
            )
            .await;
        assert_eq!(result, Ok("completed"));
        assert_eq!(sent, 2);
    };
    tokio::join!(send(), send());
    assert_eq!(exchanges.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn recovery_does_not_replay_output_or_repeat_a_failed_retry() {
    let (_directory, _store, agent) = signed_in();
    let mut count = 0;
    let result = agent
        .send_model_with(
            &REQUEST,
            async |_, _, _| {
                count += 1;
                Err::<(), _>(rejected())
            },
            async |rejected| {
                agent
                    .access_with(Some(rejected), |_| async { Ok(fixture_version(1200)) })
                    .await
            },
        )
        .await;
    assert_eq!(count, 2);
    assert_eq!(result, Err(ModelRequestError::Send(rejected())));

    for (status, output_started) in [
        (StatusCode::FORBIDDEN, false),
        (StatusCode::UNAUTHORIZED, true),
    ] {
        let mut count = 0;
        let result = agent
            .send_model_request(&REQUEST, async |_, _, output| {
                count += 1;
                if output_started {
                    output.mark_started();
                }
                Err::<(), _>(ModelSendError {
                    status: Some(status),
                    cause: "server reply",
                })
            })
            .await;
        assert_eq!(count, 1);
        assert_eq!(
            result,
            Err(ModelRequestError::Send(ModelSendError {
                status: Some(status),
                cause: "server reply"
            }))
        );
    }
}

#[tokio::test]
async fn unchanged_failed_or_replaced_credentials_do_not_replay() {
    let (_directory, _store, agent) = signed_in();
    for expected in [
        AccessError::Unchanged,
        AccessError::Refresh(RefreshError::Network),
        AccessError::AccountChanged,
    ] {
        let mut count = 0;
        let result = agent
            .send_model_with(
                &REQUEST,
                async |_, _, _| {
                    count += 1;
                    Err::<(), _>(rejected())
                },
                async |rejected| {
                    if expected == AccessError::AccountChanged {
                        agent.restore(None);
                    }
                    agent
                        .access_with(Some(rejected), move |previous| async move {
                            match expected {
                                AccessError::Unchanged => Ok(previous),
                                AccessError::Refresh(reason) => Err(reason),
                                _ => panic!("The superseded account must not be renewed"),
                            }
                        })
                        .await
                },
            )
            .await;
        assert_eq!(count, 1);
        assert_eq!(
            result,
            Err(ModelRequestError::Recovery {
                rejection: rejected(),
                reason: expected
            })
        );
    }
}

fn rejected() -> ModelSendError<&'static str> {
    ModelSendError {
        status: Some(StatusCode::UNAUTHORIZED),
        cause: "unauthorized",
    }
}

fn signed_in() -> (tempfile::TempDir, CredentialStore, Agent) {
    let directory = required(tempfile::tempdir());
    let store = CredentialStore::new(directory.path().to_owned());
    required(store.save(&fixture_credentials()));
    let agent = Agent::default();
    assert!(matches!(
        agent.restore(Some(directory.path().to_owned())),
        AccountState::SignedIn(_)
    ));
    (directory, store, agent)
}

fn required<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|reason| panic!("Model request test failed: {reason}"))
}
