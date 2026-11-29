use super::*;
use crate::{
    account::AccountState,
    codex_oauth::tests::{expire_saved_fixture, fixture_credentials, fixture_version},
};
use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt, path::Path};
use tokio::sync::oneshot;

#[tokio::test]
async fn shares_renewal_after_waiter_exits_and_persists_before_release() {
    let directory = required(tempfile::tempdir());
    let (agent, store) = signed_in(directory.path(), false);
    let direct = required(agent.access_with(None, no_exchange).await);
    assert!(required(store.load()).is_some_and(|record| direct.token() == record.access_token()));
    expire_saved_fixture(directory.path());
    agent.restore(Some(directory.path().to_owned()));

    let rotated = fixture_version(1200);
    let expected = rotated.clone();
    let (entered, paused) = oneshot::channel();
    let (release, released) = oneshot::channel();
    let first_agent = agent.clone();
    let first = tokio::spawn(async move {
        first_agent
            .access_with(None, move |_| async {
                assert!(entered.send(()).is_ok());
                required(released.await);
                Ok(rotated)
            })
            .await
    });
    required(paused.await);
    first.abort();
    let (second, ()) = tokio::join!(agent.access_with(None, no_exchange), async {
        assert_eq!(
            required(store.load()).map(|value| value.expires_at()),
            Some(1)
        );
        assert!(release.send(()).is_ok());
    });
    assert!(required(second).token() == expected.access_token());
    assert_eq!(required(store.load()).as_ref(), Some(&expected));
    let restarted = Agent::default();
    assert!(
        restarted.restore(Some(directory.path().to_owned()))
            == AccountState::SignedIn(expected.summary().clone())
    );
}

#[tokio::test]
async fn retains_rotated_tokens_when_local_save_fails() {
    let directory = required(tempfile::tempdir());
    let (agent, store) = signed_in(directory.path(), true);
    assert!(matches!(
        agent
            .access_with(None, |_| async { Err(RefreshError::TimedOut) })
            .await,
        Err(AccessError::Refresh(RefreshError::TimedOut))
    ));

    const FILE_SHARE_READ: u32 = 1;
    let lock = required(
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(directory.path().join("codex-oauth.json")),
    );
    let replacement = fixture_version(1200);
    let expected = replacement.clone();
    let result = agent.access_with(None, |_| async { Ok(replacement) }).await;
    assert!(matches!(
        result,
        Err(AccessError::Save(CredentialStoreError::Write))
    ));
    drop(lock);
    assert_eq!(
        required(store.load()).map(|value| value.expires_at()),
        Some(1)
    );
    assert!(
        required(agent.access_with(None, no_exchange).await).token() == expected.access_token()
    );
    assert_eq!(required(store.load()).as_ref(), Some(&expected));
}

#[tokio::test]
async fn rejects_revoked_and_stale_account_or_file_replacements() {
    let directory = required(tempfile::tempdir());
    let (agent, store) = signed_in(directory.path(), true);
    for error in [RefreshError::Reauthorize, RefreshError::IdentityChanged] {
        agent.restore(Some(directory.path().to_owned()));
        let reason = AccountUnavailable::Refresh(error);
        assert!(
            matches!(agent.access_with(None, move |_| async move { Err(error) }).await, Err(AccessError::Unavailable(actual)) if actual == reason)
        );
        assert!(agent.account_state() == AccountState::Unavailable(reason));
    }

    let original = required(store.load());
    agent.restore(Some(directory.path().to_owned()));
    let change = agent.clone();
    assert!(matches!(
        agent
            .access_with(None, move |_| async move {
                change.restore(None);
                Ok(fixture_version(1200))
            })
            .await,
        Err(AccessError::AccountChanged)
    ));
    assert_eq!(required(store.load()), original);

    agent.restore(Some(directory.path().to_owned()));
    let independent = CredentialStore::new(directory.path().to_owned());
    let external = fixture_version(1800);
    let expected = external.clone();
    assert!(matches!(
        agent
            .access_with(None, move |_| async move {
                required(independent.save(&external));
                Ok(fixture_version(1200))
            })
            .await,
        Err(AccessError::Unavailable(
            AccountUnavailable::CredentialsChanged
        ))
    ));
    assert_eq!(required(store.load()).as_ref(), Some(&expected));
}

fn signed_in(directory: &Path, expired: bool) -> (Agent, CredentialStore) {
    let store = CredentialStore::new(directory.to_owned());
    required(store.save(&fixture_credentials()));
    if expired {
        expire_saved_fixture(directory);
    }
    let agent = Agent::default();
    assert!(matches!(
        agent.restore(Some(directory.to_owned())),
        AccountState::SignedIn(_)
    ));
    (agent, store)
}

async fn no_exchange(_: CodexCredentials) -> Result<CodexCredentials, RefreshError> {
    panic!("An additional token exchange was attempted")
}

fn required<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|reason| panic!("Renewal test failed: {reason}"))
}
