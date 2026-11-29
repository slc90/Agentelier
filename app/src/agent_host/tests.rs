use super::*;
use agentelier_bridge::{AccountState, LoginError};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(5);

#[test]
fn host_drains_one_batch_and_requests_the_next_update() {
    let (wake, woken) = mpsc::channel();
    let connection = required(Connection::start(move || {
        wake.send(()).map_err(|_| WakeFailed)
    }));
    let queued = RESULTS_PER_UPDATE + 2;
    for _ in 0..queued {
        required(connection.restore(None));
    }
    for _ in 0..queued {
        required(woken.recv_timeout(WAIT));
    }
    let host = AgentHost {
        connection: Some(connection),
        lifecycle: Lifecycle::Running,
    };
    let mut published = 0;
    let mut rescheduled = 0;
    let mut receive = |event| {
        assert!(matches!(
            event,
            ConnectionEvent::Restored(AccountState::SignedOut)
        ));
        published += 1;
    };
    required(host.drain_batch(&mut receive, || rescheduled += 1));
    assert_eq!(rescheduled, 1);
    let mut rest = 0;
    required(host.drain_batch(
        |_| rest += 1,
        || panic!("Partial batch requested another update"),
    ));
    assert_eq!(published, RESULTS_PER_UPDATE);
    assert_eq!(rest, 2);
}

#[test]
fn primary_close_cancels_login_and_reclaims_the_host() {
    let (wake, woken) = mpsc::channel();
    let connection = required(Connection::start(move || {
        wake.send(()).map_err(|_| WakeFailed)
    }));
    let host = AgentHost {
        connection: Some(connection),
        lifecycle: Lifecycle::Running,
    };
    let directory = required(tempfile::tempdir());
    let operation = required(host.login(ConfirmedLoginDirectory(directory.path().to_owned())));
    required(woken.recv_timeout(WAIT));
    let started = required(host.connection().try_receive());
    assert!(
        matches!(started, Some(ConnectionEvent::AuthorizationLink { operation_id, .. }) if operation_id == operation)
    );
    assert!(!host.cancel_login(operation + 1));

    let mut app = App::new();
    app.insert_resource(host)
        .add_message::<WindowCloseRequested>()
        .add_message::<RequestRedraw>()
        .add_message::<AgentMessage>()
        .add_systems(Update, (begin_shutdown, finish_shutdown).chain());
    let window = app.world_mut().spawn(PrimaryWindow).id();
    app.world_mut()
        .write_message(WindowCloseRequested { window });
    app.update();
    let deadline = Instant::now() + WAIT;
    loop {
        let host = app.world().resource::<AgentHost>();
        if host.lifecycle == Lifecycle::Finished {
            break;
        }
        assert!(host.lifecycle == Lifecycle::Closing);
        assert!(Instant::now() < deadline);
        if let Some(event) = required(host.connection().try_receive()) {
            assert!(
                matches!(event, ConnectionEvent::LoginFinished { operation_id, result: Err(LoginError::Cancelled) } if operation_id == operation)
            );
        }
        thread::sleep(Duration::from_millis(5));
        app.update();
    }
    assert!(app.world().resource::<AgentHost>().connection.is_none());
    assert!(!directory.path().join("codex-oauth.json").exists());
}

fn required<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|reason| panic!("AgentHost verification failed: {reason}"))
}
