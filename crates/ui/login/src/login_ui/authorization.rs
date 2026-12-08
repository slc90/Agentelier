use super::{DirectoryConfirmed, LoginFlow, LoginSystems, LoginUi};
use agentelier_bridge_connection::{ConnectionEvent, LoginError, SubmitError};
use agentelier_ui_agent_host::{AgentHost, AgentHostSystems, AgentMessage};
use agentelier_ui_runtime::window::{WindowClosePhase, modal};
use bevy::{
    clipboard::Clipboard,
    prelude::*,
    ui_widgets::Activate,
    window::{PrimaryWindow, WindowCloseRequested},
};
use bevy_widgetry::{
    button::WidgetryButton,
    scene::WidgetrySceneCommandsExt,
    text::WidgetryText,
    text_field::{WidgetryReadOnlyTextField, WidgetryTextFieldPlugin},
    window::widgetry_window_target,
};
use std::fmt;
use tracing::{debug, error};

const WAITING: &str = "请在浏览器中打开链接，选择 ChatGPT 账号并完成授权。";

#[derive(Component)]
pub(super) struct AuthorizationLink(String);

#[derive(Component)]
pub(super) struct Status;

#[derive(Message)]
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
    app.add_message::<AuthorizationFailed>().add_systems(
        Update,
        (super::receive_account, receive, start, super::sync_entry)
            .chain()
            .after(AgentHostSystems)
            .in_set(LoginSystems),
    );
}

fn start(
    mut directory: MessageReader<DirectoryConfirmed>,
    host: Res<AgentHost>,
    mut ui: ResMut<LoginUi>,
    mut failures: MessageWriter<AuthorizationFailed>,
) {
    let Some(DirectoryConfirmed(directory)) = directory.read().next() else {
        return;
    };
    if !matches!(ui.flow, LoginFlow::DirectoryConfirmed) {
        return;
    }
    match host.login(directory.clone()) {
        Ok(operation_id) => {
            ui.flow = LoginFlow::CheckingCredentials { operation_id };
            debug!(operation_id, "正在尝试使用所选目录中的 Codex 凭据");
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
    host: Res<AgentHost>,
    main: Single<Entity, With<PrimaryWindow>>,
    mut ui: ResMut<LoginUi>,
    mut failures: MessageWriter<AuthorizationFailed>,
    mut commands: Commands,
) {
    for AgentMessage(event) in messages.read() {
        let (operation_id, window) = match ui.flow {
            LoginFlow::CheckingCredentials { operation_id } => (operation_id, None),
            LoginFlow::Authorizing {
                operation_id,
                window,
            } => (operation_id, window),
            _ => continue,
        };
        match event {
            ConnectionEvent::AuthorizationLink {
                operation_id: incoming,
                url,
            } if *incoming == operation_id
                && matches!(ui.flow, LoginFlow::CheckingCredentials { .. })
                && !host.is_closing() =>
            {
                let window = commands
                    .spawn_scene_with_error_handler(authorization_window(*main, url.clone()))
                    .id();
                ui.flow = LoginFlow::Authorizing {
                    operation_id,
                    window: Some(window),
                };
                debug!(operation_id, "授权窗口正在等待浏览器");
            }
            ConnectionEvent::LoginFinished {
                operation_id: incoming,
                result,
            } if *incoming == operation_id => {
                ui.flow = LoginFlow::Idle;
                if let Some(window) = window {
                    commands
                        .entity(window)
                        .remove::<AuthorizationLink>()
                        .insert(WindowClosePhase::Requested);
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

pub(super) fn on_native_close(
    mut requests: MessageReader<WindowCloseRequested>,
    ui: Res<LoginUi>,
    mut commands: Commands,
) {
    let LoginFlow::Authorizing {
        window: Some(root), ..
    } = ui.flow
    else {
        requests.clear();
        return;
    };
    for request in requests.read() {
        let window = request.window;
        commands.queue(move |world: &mut World| {
            if widgetry_window_target(world, root) == Some(window) {
                cancel_authorization(world);
            }
        });
    }
}

pub(super) fn cancel_authorization(world: &mut World) -> bool {
    let LoginFlow::Authorizing {
        operation_id,
        window: Some(root),
    } = world.resource::<LoginUi>().flow
    else {
        return false;
    };
    world.resource::<AgentHost>().cancel_login(operation_id);
    world.resource_mut::<LoginUi>().flow = LoginFlow::Authorizing {
        operation_id,
        window: None,
    };
    world
        .entity_mut(root)
        .remove::<AuthorizationLink>()
        .insert(WindowClosePhase::Requested);
    true
}

fn copy_link(
    _: On<Activate>,
    ui: Res<LoginUi>,
    links: Query<&AuthorizationLink>,
    mut status: Query<&mut Text, With<Status>>,
    mut clipboard: ResMut<Clipboard>,
) {
    copy_authorization_link(&ui, &links, &mut status, &mut clipboard);
}

pub(super) fn copy_authorization_link(
    ui: &LoginUi,
    links: &Query<&AuthorizationLink>,
    status: &mut Query<&mut Text, With<Status>>,
    clipboard: &mut Clipboard,
) -> bool {
    let LoginFlow::Authorizing {
        window: Some(root), ..
    } = ui.flow
    else {
        return false;
    };
    let Ok(AuthorizationLink(url)) = links.get(root) else {
        return false;
    };
    let copied = clipboard.set_text(url).is_ok();
    let label = if copied {
        "已复制授权链接。请在浏览器中打开并完成授权。"
    } else {
        "无法复制到剪贴板，请手动选中并复制链接。"
    };
    for mut status in status {
        status.0 = label.to_owned();
    }
    copied
}

fn authorization_window(parent: Entity, url: String) -> impl Scene {
    let link = url.clone();
    bsn! {
        Name("BrowserAuthorizationWindow")
        template(move |_| Ok(AuthorizationLink(url.clone())))
        @modal(
            parent, "Codex 浏览器授权", (640, 270),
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
                    Text(WAITING) WidgetryText--
                    Name("AuthorizationLink")
                    @WidgetryReadOnlyTextField {
                        @value: {link}, @multiline: true, @visible_lines: {Some(3.0)},
                    }
                    Node { width: percent(100) }--
                    Name("AuthorizationCopy")
                    @WidgetryButton {
                        @children: {Some(Box::new(bsn_list! {
                            Text("复制链接") WidgetryText template(|_| Ok(Pickable::IGNORE))
                        }) as Box<dyn SceneList>)},
                    }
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
