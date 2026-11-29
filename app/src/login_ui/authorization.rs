use super::{DirectoryConfirmed, LoginFlow, LoginUi};
use crate::agent_host::{AgentHost, AgentHostSystems, AgentMessage};
use agentelier_bridge::{ConnectionEvent, LoginError, SubmitError};
use bevy::{
    clipboard::Clipboard,
    prelude::*,
    ui_widgets::Activate,
    window::{
        CursorSystems, MonitorSelection, PrimaryWindow, RequestRedraw, WindowCloseRequested,
        WindowClosing, WindowPosition,
    },
};
use bevy_widgetry::{
    button::WidgetryButton,
    scene::WidgetrySceneCommandsExt,
    text::WidgetryText,
    text_field::{WidgetryReadOnlyTextField, WidgetryTextFieldHeadless, WidgetryTextFieldPlugin},
    window::{
        WidgetryModalWindow, WidgetryWindowBackground, WidgetryWindowControlsConfig,
        WidgetryWindowTitle, owned_widgetry_window, widgetry_window_target,
    },
};
use std::fmt;
use tracing::{debug, error};

#[cfg(test)]
mod tests;

const PREPARING: &str = "正在准备授权链接…";
const WAITING: &str = "请在浏览器中打开链接，选择 ChatGPT 账号并完成授权。";

#[derive(Component)]
enum Phase {
    Preparing,
    Waiting(String),
}

#[derive(Component)]
struct Status;

#[derive(Component)]
struct LinkField;

#[derive(Component)]
struct ReadyControl;

#[derive(Component, Clone, Copy)]
enum Closing {
    Requested,
    Notified,
}

#[derive(Message)]
#[allow(
    dead_code,
    reason = "The error window consumes the authorization failure"
)]
pub(super) struct AuthorizationFailed(pub(super) AuthorizationFailure);

#[derive(Clone, Copy)]
pub(super) enum AuthorizationFailure {
    Submit(SubmitError),
    Login(LoginError),
}

impl fmt::Display for AuthorizationFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Submit(reason) => reason.fmt(f),
            Self::Login(reason) => reason.fmt(f),
        }
    }
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryTextFieldPlugin>() {
        app.add_plugins(WidgetryTextFieldPlugin);
    }
    app.add_message::<AuthorizationFailed>()
        .add_systems(
            Update,
            (
                super::receive_account,
                receive,
                start,
                render,
                super::sync_entry,
            )
                .chain()
                .after(AgentHostSystems),
        )
        .add_systems(
            Last,
            (on_native_close, remove_closed)
                .chain()
                .after(CursorSystems::Update),
        );
}

fn start(
    mut directory: MessageReader<DirectoryConfirmed>,
    host: Res<AgentHost>,
    main: Single<Entity, With<PrimaryWindow>>,
    mut ui: ResMut<LoginUi>,
    mut failures: MessageWriter<AuthorizationFailed>,
    mut commands: Commands,
) {
    let Some(DirectoryConfirmed(directory)) = directory.read().next() else {
        return;
    };
    if !matches!(ui.flow, LoginFlow::DirectoryConfirmed) {
        return;
    }
    match host.login(directory.clone()) {
        Ok(operation_id) => {
            let window = commands
                .spawn_scene_with_error_handler(authorization_window(*main))
                .id();
            ui.flow = LoginFlow::Authorizing {
                operation_id,
                window: Some(window),
            };
            debug!(operation_id, "授权窗口正在准备链接");
        }
        Err(reason) => {
            ui.flow = LoginFlow::Idle;
            let reason = AuthorizationFailure::Submit(reason);
            error!(%reason, "无法提交登录操作");
            failures.write(AuthorizationFailed(reason));
        }
    }
}

fn receive(
    mut messages: MessageReader<AgentMessage>,
    mut ui: ResMut<LoginUi>,
    mut phases: Query<&mut Phase>,
    mut failures: MessageWriter<AuthorizationFailed>,
    mut commands: Commands,
) {
    for AgentMessage(event) in messages.read() {
        let LoginFlow::Authorizing {
            operation_id,
            window,
        } = ui.flow
        else {
            continue;
        };
        match event {
            ConnectionEvent::AuthorizationLink {
                operation_id: incoming,
                url,
            } if *incoming == operation_id => {
                if let Some(window) = window
                    && let Ok(mut phase) = phases.get_mut(window)
                    && matches!(*phase, Phase::Preparing)
                {
                    *phase = Phase::Waiting(url.clone());
                    debug!(operation_id, "授权窗口正在等待浏览器");
                }
            }
            ConnectionEvent::LoginFinished {
                operation_id: incoming,
                result,
            } if *incoming == operation_id => {
                ui.flow = LoginFlow::Idle;
                if let Some(window) = window {
                    commands
                        .entity(window)
                        .remove::<Phase>()
                        .insert(Closing::Requested);
                }
                if let Err(reason) = result
                    && *reason != LoginError::Cancelled
                {
                    failures.write(AuthorizationFailed(AuthorizationFailure::Login(*reason)));
                }
            }
            _ => {}
        }
    }
}

fn render(
    phase: Query<&Phase, Changed<Phase>>,
    field: Query<Entity, With<LinkField>>,
    mut controls: Query<&mut Visibility, With<ReadyControl>>,
    mut status: Query<&mut Text, With<Status>>,
    mut commands: Commands,
) {
    let Ok(Phase::Waiting(url)) = phase.single() else {
        return;
    };
    let field = field
        .single()
        .unwrap_or_else(|_| panic!("Authorization window lost its link field"));
    WidgetryTextFieldHeadless::set_text(&mut commands, field, url.clone());
    for mut visibility in &mut controls {
        *visibility = Visibility::Inherited;
    }
    for mut status in &mut status {
        status.0 = WAITING.to_owned();
    }
}

fn on_native_close(
    mut requests: MessageReader<WindowCloseRequested>,
    ui: Res<LoginUi>,
    mut commands: Commands,
) {
    let LoginFlow::Authorizing {
        operation_id,
        window: Some(root),
    } = ui.flow
    else {
        requests.clear();
        return;
    };
    for request in requests.read() {
        let window = request.window;
        commands.queue(move |world: &mut World| {
            if widgetry_window_target(world, root) != Some(window) {
                return;
            }
            world.resource::<AgentHost>().cancel_login(operation_id);
            world.resource_mut::<LoginUi>().flow = LoginFlow::Authorizing {
                operation_id,
                window: None,
            };
            world
                .entity_mut(root)
                .remove::<Phase>()
                .insert(Closing::Requested);
        });
    }
}

fn remove_closed(world: &mut World) {
    let windows: Vec<_> = world
        .query::<(Entity, &Closing)>()
        .iter(world)
        .map(|(window, phase)| (window, *phase))
        .collect();
    for (root, phase) in windows {
        // The render world needs one extraction to release the DX12 surface before the native window is destroyed.
        if matches!(phase, Closing::Requested)
            && let Some(window) = widgetry_window_target(world, root)
            && world.get::<Window>(window).is_some()
        {
            world.write_message(WindowClosing { window });
            world.entity_mut(root).insert(Closing::Notified);
            world.write_message(RequestRedraw);
        } else {
            world.entity_mut(root).despawn();
        }
    }
}

fn copy_link(
    _: On<Activate>,
    ui: Res<LoginUi>,
    phase: Query<&Phase>,
    mut status: Query<&mut Text, With<Status>>,
    mut clipboard: ResMut<Clipboard>,
) {
    let LoginFlow::Authorizing {
        window: Some(root), ..
    } = ui.flow
    else {
        return;
    };
    let Ok(Phase::Waiting(url)) = phase.get(root) else {
        return;
    };
    let label = if clipboard.set_text(url).is_ok() {
        "已复制授权链接。请在浏览器中打开并完成授权。"
    } else {
        "无法复制到剪贴板，请手动选中并复制链接。"
    };
    for mut status in &mut status {
        status.0 = label.to_owned();
    }
}

fn authorization_window(parent: Entity) -> impl Scene {
    bsn! {
        Name("BrowserAuthorizationWindow")
        template(|_| Ok(Phase::Preparing))
        template(move |_| Ok(WidgetryModalWindow { parent }))
        @owned_widgetry_window(
            Window {
                title: "Codex 浏览器授权".into(),
                resolution: (640, 270).into(),
                position: WindowPosition::Centered(MonitorSelection::Current),
                resizable: false,
                ..default()
            },
            WidgetryWindowControlsConfig { minimize_visible: false, maximize_visible: false, close_visible: true, resizable: false },
            WidgetryWindowBackground::Theme,
            Default::default(),
            bsn_list! {
                WidgetryWindowTitle WidgetryText
                Node { margin: UiRect::left(px(12)) }
                template(|_| Ok(Pickable::IGNORE))
            },
            bsn_list! {
                Node {
                    width: percent(100),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(px(20)),
                    row_gap: px(14),
                }
                Children [
                    Name("AuthorizationStatus")
                    template(|_| Ok(Status))
                    Text(PREPARING) WidgetryText--
                    Name("AuthorizationLink")
                    @WidgetryReadOnlyTextField { @multiline: true, @visible_lines: {Some(3.0)}, }
                    template(|_| Ok(LinkField))
                    template(|_| Ok(ReadyControl))
                    Visibility::Hidden
                    Node { width: percent(100) }--
                    Name("AuthorizationCopy")
                    @WidgetryButton {
                        @children: {Some(Box::new(bsn_list! {
                            Text("复制链接") WidgetryText template(|_| Ok(Pickable::IGNORE))
                        }) as Box<dyn SceneList>)},
                    }
                    template(|_| Ok(ReadyControl))
                    Visibility::Hidden
                    Node {
                        align_self: AlignSelf::FlexEnd,
                        padding: UiRect::horizontal(px(14)),
                        height: px(34),
                        align_items: AlignItems::Center,
                    }
                    on(copy_link)
                ]
            }
        )
    }
}
