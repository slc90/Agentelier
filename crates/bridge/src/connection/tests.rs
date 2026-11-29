use super::*;
use crate::{AccountState, LoginError};
use std::{
    sync::{Weak, atomic::AtomicBool},
    thread,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(5);
static BROWSER: Mutex<()> = Mutex::new(());

#[test]
fn login_and_recovery_results_are_queued_before_waking() {
    let _browser = lock(&BROWSER);
    let (sent, received) = mpsc::channel();
    let target = Arc::new(Mutex::new(Weak::<Connection>::new()));
    let observer = Arc::clone(&target);
    let connection = Arc::new(required(Connection::start(move || {
        let owner = lock(&observer)
            .upgrade()
            .unwrap_or_else(|| panic!("Bridge observer lost connection"));
        let event =
            required(owner.try_receive()).unwrap_or_else(|| panic!("Wake preceded enqueue"));
        required(sent.send(event));
        Ok(())
    })));
    *lock(&target) = Arc::downgrade(&connection);
    required(connection.restore(None));
    assert!(matches!(
        required(received.recv_timeout(WAIT)),
        ConnectionEvent::Restored(AccountState::SignedOut)
    ));
    let first = required(connection.login(std::env::temp_dir()));
    assert!(
        matches!(required(received.recv_timeout(WAIT)), ConnectionEvent::AuthorizationLink { operation_id, .. } if operation_id == first)
    );
    assert!(!connection.cancel_login(first + 1));
    assert!(connection.cancel_login(first));
    assert!(
        matches!(required(received.recv_timeout(WAIT)), ConnectionEvent::LoginFinished { operation_id, result: Err(LoginError::Cancelled) } if operation_id == first)
    );
    let second = required(connection.login(std::env::temp_dir()));
    assert!(second > first);
    assert!(
        matches!(required(received.recv_timeout(WAIT)), ConnectionEvent::AuthorizationLink { operation_id, .. } if operation_id == second)
    );
    connection.begin_close();
    assert_eq!(connection.restore(None), Err(SubmitError::Closed));
    assert_eq!(
        connection.login(std::env::temp_dir()),
        Err(SubmitError::Closed)
    );
    wait_until(|| connection.is_finished());
    assert!(received.try_recv().is_err());
    assert!(
        matches!(required(connection.try_receive()), Some(ConnectionEvent::LoginFinished { operation_id, result: Err(LoginError::Cancelled) }) if operation_id == second)
    );
}

#[test]
fn cancels_a_login_before_the_command_is_dequeued() {
    let _browser = lock(&BROWSER);
    let (entered, waiting) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let paused = Mutex::new(paused);
    let held = AtomicBool::new(false);
    let connection = required(Connection::start(move || {
        if !held.swap(true, Ordering::AcqRel) {
            required(entered.send(()));
            required(lock(&paused).recv_timeout(WAIT));
        }
        Ok(())
    }));
    let first = required(connection.login(std::env::temp_dir()));
    required(waiting.recv_timeout(WAIT));
    let queued = required(connection.login(std::env::temp_dir()));
    for _ in 0..32 {
        required(connection.restore(None));
    }
    assert!(connection.cancel_login(queued));
    assert!(connection.cancel_login(first));
    required(resume.send(()));
    wait_until(
        || matches!(required(connection.try_receive()), Some(ConnectionEvent::LoginFinished { operation_id, result: Err(LoginError::Cancelled) }) if operation_id == queued),
    );
    connection.join();
}

#[test]
fn reports_delivery_failures_and_keeps_enqueued_results() {
    let connection = required(Connection::start(|| Err(WakeFailed)));
    required(connection.restore(None));
    wait_until(|| connection.take_delivery_error() == Some(DeliveryError::WakeFailed));
    assert!(matches!(
        required(connection.try_receive()),
        Some(ConnectionEvent::Restored(AccountState::SignedOut))
    ));
    connection.join();

    let connection = required(Connection::start(|| {
        panic!("Closed result queue must not wake")
    }));
    let (_sent, replacement) = mpsc::channel();
    drop(std::mem::replace(
        &mut *lock(&connection.results),
        replacement,
    ));
    required(connection.restore(None));
    wait_until(|| connection.take_delivery_error() == Some(DeliveryError::ResultsClosed));
    connection.join();
}

fn wait_until(mut complete: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !complete() {
        assert!(Instant::now() < deadline, "Bridge verification timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

fn required<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|reason| panic!("Bridge verification failed: {reason}"))
}
