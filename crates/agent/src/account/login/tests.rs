use super::*;
use crate::{
    account::AccountState,
    codex_oauth::tests::{BROWSER_PORTS, fixture_credentials},
};
use std::{path::Path, sync::mpsc, time::Duration};
use tokio::sync::oneshot;

#[tokio::test]
async fn login_only_publishes_after_saving() {
    let directory = required(tempfile::tempdir());
    let store = CredentialStore::new(directory.path().to_owned());
    let agent = Agent::default();
    let attempt = required(agent.begin_login(11, directory.path().to_owned()));
    assert!(matches!(
        agent.begin_login(12, directory.path().to_owned()),
        Err(LoginError::Busy)
    ));
    let credentials = fixture_credentials();
    let expected = credentials.summary().clone();
    let (entered, writing) = oneshot::channel();
    let (resume, paused) = mpsc::channel();
    let (result, ()) = tokio::join!(
        attempt.finish(Ok(credentials), move |store, credentials| {
            entered
                .send(())
                .unwrap_or_else(|()| panic!("Commit observer disappeared"));
            required(paused.recv_timeout(Duration::from_secs(5)));
            store.save(credentials)
        }),
        async {
            required(writing.await);
            assert!(agent.account_state() == AccountState::SignedOut);
            assert!(required(store.load()).is_none());
            assert!(!agent.cancel_login(12));
            assert!(!agent.cancel_login(11));
            required(resume.send(()));
        }
    );
    assert!(required(result) == expected);
    assert!(agent.account_state() == AccountState::SignedIn(expected.clone()));
    assert!(
        Agent::default().restore(Some(directory.path().to_owned()))
            == AccountState::SignedIn(expected)
    );
}

#[tokio::test]
async fn cancelled_and_failed_attempts_release_the_operation() {
    let _ports = BROWSER_PORTS.lock().await;
    let directory = required(tempfile::tempdir());
    let agent = Agent::default();
    let attempt = required(agent.begin_login(21, directory.path().to_owned()));
    let outcome = attempt
        .run(|link| {
            assert!(link.starts_with("https://auth.openai.com/oauth/authorize"));
            assert!(!agent.cancel_login(20));
            assert!(agent.cancel_login(21));
        })
        .await;
    assert!(matches!(outcome, Err(LoginError::Cancelled)));
    assert!(required(CredentialStore::new(directory.path().to_owned()).load()).is_none());

    let attempt = required(agent.begin_login(22, directory.path().to_owned()));
    assert!(agent.cancel_login(22));
    assert!(matches!(
        attempt
            .finish(Ok(fixture_credentials()), |_, _| panic!(
                "A cancelled operation tried to save"
            ))
            .await,
        Err(LoginError::Cancelled)
    ));

    for (operation, reason) in [
        (23, AuthorizationError::Denied),
        (24, AuthorizationError::TimedOut),
        (25, AuthorizationError::InvalidCallback),
    ] {
        let attempt = required(agent.begin_login(operation, directory.path().to_owned()));
        assert!(matches!(
            attempt.finish(Err(reason), |_, _| panic!("A failed authorization tried to save")).await,
            Err(LoginError::Authorization(actual)) if actual == reason
        ));
    }
    let attempt = required(agent.begin_login(26, Path::new("invalid").to_owned()));
    assert!(matches!(
        attempt
            .finish(Ok(fixture_credentials()), CredentialStore::save)
            .await,
        Err(LoginError::Save(CredentialStoreError::Directory(_)))
    ));
    assert!(agent.account_state() == AccountState::SignedOut);

    let attempt = required(agent.begin_login(27, directory.path().to_owned()));
    assert!(!agent.cancel_login(22));
    required(
        attempt
            .finish(Ok(fixture_credentials()), CredentialStore::save)
            .await,
    );
    assert!(required(CredentialStore::new(directory.path().to_owned()).load()).is_some());
}

fn required<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|reason| panic!("Login test failed: {reason}"))
}
