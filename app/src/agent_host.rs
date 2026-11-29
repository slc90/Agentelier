use crate::{
    config::{AppConfig, ConfirmedLoginDirectory},
    diagnostics,
};
use agentelier_bridge::{Connection, ConnectionEvent, DeliveryError, SubmitError, WakeFailed};
use bevy::{
    prelude::*,
    window::{PrimaryWindow, RequestRedraw, WindowCloseRequested, WindowCreated},
    winit::{EventLoopProxyWrapper, WinitUserEvent},
};
use tracing::{debug, error};

const RESULTS_PER_UPDATE: usize = 32;

#[cfg(test)]
mod tests;

pub(crate) struct AgentHostPlugin;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct AgentHostSystems;

#[derive(Message)]
#[allow(dead_code, reason = "The login UI subscribes in its own increment")]
pub(crate) struct AgentMessage(pub(crate) ConnectionEvent);

#[derive(Resource, Default)]
pub(crate) struct AgentHost {
    connection: Option<Connection>,
    lifecycle: Lifecycle,
}

#[derive(Default, PartialEq, Eq)]
enum Lifecycle {
    #[default]
    WaitingForWindow,
    Running,
    Closing,
    Finished,
}

impl Plugin for AgentHostPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AgentHost>()
            .add_message::<AgentMessage>()
            .add_systems(
                Update,
                (begin_shutdown, start_after_window, receive, finish_shutdown)
                    .chain()
                    .in_set(AgentHostSystems),
            );
    }
}

impl AgentHost {
    #[allow(
        dead_code,
        reason = "The authorization UI submits login in its own increment"
    )]
    pub(crate) fn login(&self, directory: ConfirmedLoginDirectory) -> Result<u64, SubmitError> {
        if self.lifecycle != Lifecycle::Running {
            return Err(SubmitError::Closed);
        }
        self.connection().login(directory.0)
    }

    #[allow(
        dead_code,
        reason = "The authorization UI submits cancellation in its own increment"
    )]
    pub(crate) fn cancel_login(&self, operation_id: u64) -> bool {
        self.lifecycle == Lifecycle::Running && self.connection().cancel_login(operation_id)
    }

    fn connection(&self) -> &Connection {
        self.connection
            .as_ref()
            .unwrap_or_else(|| panic!("Running AgentHost lost its connection"))
    }

    fn drain_batch(
        &self,
        mut publish: impl FnMut(ConnectionEvent),
        wake: impl FnOnce(),
    ) -> Result<(), DeliveryError> {
        let Some(connection) = &self.connection else {
            return Ok(());
        };
        if let Some(reason) = connection.take_delivery_error() {
            error!(%reason, "Agent 结果交付失败");
        }
        for _ in 0..RESULTS_PER_UPDATE {
            let Some(result) = connection.try_receive()? else {
                return Ok(());
            };
            publish(result);
        }
        wake();
        Ok(())
    }
}

fn start_after_window(
    mut host: ResMut<AgentHost>,
    config: Res<AppConfig>,
    proxy: Res<EventLoopProxyWrapper>,
    main_window: Query<Entity, With<PrimaryWindow>>,
    mut created: MessageReader<WindowCreated>,
) -> Result {
    let opened = created
        .read()
        .any(|event| main_window.contains(event.window));
    if host.lifecycle != Lifecycle::WaitingForWindow || !opened {
        return Ok(());
    }
    let proxy = (**proxy).clone();
    let connection = Connection::start(move || {
        proxy
            .send_event(WinitUserEvent::WakeUp)
            .map_err(|_| WakeFailed)
    })
    .map_err(diagnostics::operation)?;
    connection
        .restore(config.login_directory.clone())
        .map_err(diagnostics::operation)?;
    host.connection = Some(connection);
    host.lifecycle = Lifecycle::Running;
    debug!("主窗口已打开，已提交 Agent 启动恢复");
    Ok(())
}

fn receive(
    host: Res<AgentHost>,
    proxy: Res<EventLoopProxyWrapper>,
    mut messages: MessageWriter<AgentMessage>,
) -> Result {
    let mut wake_failed = false;
    host.drain_batch(
        |event| {
            if matches!(&event, ConnectionEvent::Restored(_)) {
                debug!("已向应用发布 Agent 启动恢复结果");
            }
            messages.write(AgentMessage(event));
        },
        || {
            wake_failed = proxy.send_event(WinitUserEvent::WakeUp).is_err();
        },
    )
    .map_err(diagnostics::operation)?;
    if wake_failed {
        return Err(diagnostics::operation(DeliveryError::WakeFailed));
    }
    Ok(())
}

fn begin_shutdown(
    mut host: ResMut<AgentHost>,
    main_window: Query<Entity, With<PrimaryWindow>>,
    mut requests: MessageReader<WindowCloseRequested>,
) {
    let requested = requests
        .read()
        .any(|request| main_window.contains(request.window));
    if requested
        && matches!(
            host.lifecycle,
            Lifecycle::WaitingForWindow | Lifecycle::Running
        )
    {
        if let Some(connection) = &host.connection {
            connection.begin_close();
        }
        host.lifecycle = Lifecycle::Closing;
        debug!("主窗口请求退出，正在等待 Agent 后台收尾");
    }
}

fn finish_shutdown(
    mut host: ResMut<AgentHost>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut exit: MessageWriter<AppExit>,
) {
    if host.lifecycle != Lifecycle::Closing {
        return;
    }
    if host
        .connection
        .as_ref()
        .is_some_and(|connection| !connection.is_finished())
    {
        redraw.write(RequestRedraw);
        return;
    }
    if let Some(connection) = host.connection.take() {
        connection.join();
    }
    host.lifecycle = Lifecycle::Finished;
    debug!("Agent 后台已回收，退出应用");
    exit.write(AppExit::Success);
}
