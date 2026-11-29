use super::*;
use crate::codex_oauth::{
    CredentialStore,
    tests::{BROWSER_PORTS, fixture_credentials},
};
use std::{
    net::{Ipv4Addr, TcpListener},
    sync::mpsc as channel,
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn runs_restore_and_targeted_login_cancellation_then_closes() {
    let _ports = BROWSER_PORTS.lock().await;
    let (events, received) = channel::channel();
    let worker = required(Worker::spawn(move |event| required(events.send(event))));
    required(worker.submit(WorkerCommand::Restore(None)));
    assert!(matches!(
        event(&received),
        WorkerEvent::Restored(AccountState::SignedOut)
    ));
    let (respond, response) = oneshot::channel();
    required(worker.submit(WorkerCommand::AccessCredential(respond)));
    assert!(matches!(
        required(response.await),
        Err(WorkerAccessError::Access(AccessError::SignedOut))
    ));

    let folder = required(tempfile::tempdir());
    for id in [10, 11] {
        required(worker.submit(WorkerCommand::Login {
            operation_id: id,
            directory: folder.path().to_owned(),
        }));
        assert!(
            matches!(event(&received), WorkerEvent::AuthorizationLink { operation_id, url } if operation_id == id && url.starts_with("https://auth.openai.com/oauth/authorize"))
        );
        assert!(!worker.cancel_login(12));
        if id == 10 {
            required(worker.submit(WorkerCommand::Restore(None)));
            assert!(matches!(
                event(&received),
                WorkerEvent::Restored(AccountState::SignedOut)
            ));
            assert!(worker.cancel_login(id));
        } else {
            worker.begin_close();
        }
        assert!(
            matches!(event(&received), WorkerEvent::LoginFinished { operation_id, result: Err(LoginError::Cancelled) } if operation_id == id)
        );
        drop(required(TcpListener::bind((Ipv4Addr::LOCALHOST, 1455))));
    }
    assert_eq!(
        worker.submit(WorkerCommand::Restore(None)),
        Err(SubmitError::Closed)
    );
    worker.join();
    assert!(received.recv_timeout(WAIT).is_err());
    assert!(required(CredentialStore::new(folder.path().to_owned()).load()).is_none());
}

#[test]
fn shutdown_waits_for_a_started_commit_and_keeps_the_record() {
    let folder = required(tempfile::tempdir());
    let (events, received) = channel::channel();
    let (writing, entered) = channel::channel();
    let (resume, paused) = channel::channel();
    let paused = Arc::new(Mutex::new(paused));
    let worker = required(Worker::spawn_with(
        move |event| required(events.send(event)),
        move |attempt, _| {
            let writing = writing.clone();
            let paused = Arc::clone(&paused);
            async move {
                attempt
                    .finish_for_test(Ok(fixture_credentials()), move |store, credentials| {
                        required(writing.send(()));
                        let paused = paused
                            .lock()
                            .unwrap_or_else(|_| panic!("Commit test lock was poisoned"));
                        required(paused.recv_timeout(WAIT));
                        store.save(credentials)
                    })
                    .await
            }
        },
    ));
    required(worker.submit(WorkerCommand::Login {
        operation_id: 20,
        directory: folder.path().to_owned(),
    }));
    required(entered.recv_timeout(WAIT));
    worker.begin_close();
    assert!(!worker.is_finished());
    assert!(!worker.cancel_login(20));
    required(resume.send(()));
    assert!(matches!(
        event(&received),
        WorkerEvent::AccountChanged(AccountState::SignedIn(_))
    ));
    assert!(matches!(
        event(&received),
        WorkerEvent::LoginFinished {
            operation_id: 20,
            result: Ok(())
        }
    ));
    worker.join();

    let (events, received) = channel::channel();
    let restarted = required(Worker::spawn(move |event| required(events.send(event))));
    required(restarted.submit(WorkerCommand::Restore(Some(folder.path().to_owned()))));
    assert!(matches!(
        event(&received),
        WorkerEvent::Restored(AccountState::SignedIn(_))
    ));
    restarted.join();
}

#[test]
fn idle_worker_can_close_and_be_joined() {
    let worker = required(Worker::spawn(|_| {
        panic!("An idle worker should not deliver events")
    }));
    worker.begin_close();
    assert_eq!(
        worker.submit(WorkerCommand::Restore(None)),
        Err(SubmitError::Closed)
    );
    worker.join();
}

fn event(receiver: &channel::Receiver<WorkerEvent>) -> WorkerEvent {
    required(receiver.recv_timeout(WAIT))
}

fn required<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|reason| panic!("Worker test failed: {reason}"))
}
