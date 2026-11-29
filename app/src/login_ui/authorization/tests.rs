use super::*;
use agentelier_agent::codex_oauth::AuthorizationError;

#[test]
fn only_the_current_operation_changes_the_link_and_completes_the_window() {
    let mut app = App::new();
    app.init_resource::<LoginUi>()
        .add_message::<AgentMessage>()
        .add_message::<AuthorizationFailed>()
        .add_systems(Update, receive);
    let window = app.world_mut().spawn(Phase::Preparing).id();
    app.world_mut().resource_mut::<LoginUi>().flow = LoginFlow::Authorizing {
        operation_id: 2,
        window: Some(window),
    };
    app.world_mut()
        .write_message(AgentMessage(ConnectionEvent::AuthorizationLink {
            operation_id: 1,
            url: "stale".into(),
        }));
    app.world_mut()
        .write_message(AgentMessage(ConnectionEvent::LoginFinished {
            operation_id: 1,
            result: Err(LoginError::Authorization(AuthorizationError::Denied)),
        }));
    app.update();
    assert!(matches!(
        app.world().get::<Phase>(window),
        Some(Phase::Preparing)
    ));
    let mut failures = app
        .world()
        .resource::<Messages<AuthorizationFailed>>()
        .get_cursor();
    assert!(failures.read(app.world().resource()).next().is_none());

    app.world_mut()
        .write_message(AgentMessage(ConnectionEvent::AuthorizationLink {
            operation_id: 2,
            url: "current".into(),
        }));
    app.update();
    assert!(
        matches!(app.world().get::<Phase>(window), Some(Phase::Waiting(value)) if value == "current")
    );
    app.world_mut()
        .write_message(AgentMessage(ConnectionEvent::LoginFinished {
            operation_id: 2,
            result: Err(LoginError::Cancelled),
        }));
    app.update();
    assert!(matches!(
        app.world().resource::<LoginUi>().flow,
        LoginFlow::Idle
    ));
    assert!(app.world().get::<Phase>(window).is_none());
    assert!(app.world().get::<Closing>(window).is_some());
    assert!(failures.read(app.world().resource()).next().is_none());
}
