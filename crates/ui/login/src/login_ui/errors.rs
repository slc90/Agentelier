use super::{
    DirectorySelectionFailed, LoginFlow, LoginSystems, LoginUi,
    authorization::{self, AuthorizationFailed},
};
use agentelier_bridge_connection::{AccountState, AccountUnavailable, ConnectionEvent};
use agentelier_ui_agent_host::AgentMessage;
use agentelier_ui_runtime::window::{
    FinishWindowClosing, WindowClosePhase, WindowClosingPlugin, modal,
};
use bevy::{
    prelude::*,
    ui_widgets::Activate,
    window::{CursorSystems, PrimaryWindow, WindowCloseRequested},
};
use bevy_widgetry::{
    button::WidgetryButton, scene::WidgetrySceneCommandsExt, text::WidgetryText,
    window::widgetry_window_target,
};
use std::collections::VecDeque;

#[derive(Resource, Default)]
pub(super) struct ErrorUi {
    window: Option<Entity>,
    pending: VecDeque<String>,
    account_problem: Option<AccountUnavailable>,
}

impl ErrorUi {
    pub(super) fn is_busy(&self) -> bool {
        self.window.is_some() || !self.pending.is_empty()
    }
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WindowClosingPlugin>() {
        app.add_plugins(WindowClosingPlugin);
    }
    app.init_resource::<ErrorUi>()
        .add_systems(
            Update,
            (collect_failures, show_next).chain().after(LoginSystems),
        )
        .add_systems(
            Last,
            (authorization::on_native_close, on_native_close)
                .chain()
                .after(CursorSystems::Update)
                .before(FinishWindowClosing),
        );
}

fn collect_failures(
    mut directory: MessageReader<DirectorySelectionFailed>,
    mut authorization: MessageReader<AuthorizationFailed>,
    mut account: MessageReader<AgentMessage>,
    mut ui: ResMut<ErrorUi>,
) {
    for DirectorySelectionFailed(reason) in directory.read() {
        ui.pending.push_back(reason.to_string());
    }
    for AuthorizationFailed(reason) in authorization.read() {
        ui.pending.push_back(reason.to_string());
    }
    for AgentMessage(message) in account.read() {
        let (ConnectionEvent::Restored(account) | ConnectionEvent::AccountChanged(account)) =
            message
        else {
            continue;
        };
        let problem = match account {
            AccountState::Unavailable(reason) => Some(*reason),
            AccountState::SignedOut | AccountState::SignedIn(_) => None,
        };
        if problem != ui.account_problem {
            ui.account_problem = problem;
            if let Some(reason) = problem {
                ui.pending.push_back(reason.to_string());
            }
        }
    }
}

fn show_next(
    mut errors: ResMut<ErrorUi>,
    login: Res<LoginUi>,
    primary: Single<Entity, With<PrimaryWindow>>,
    mut commands: Commands,
) {
    if errors.window.is_some()
        || !matches!(login.flow, LoginFlow::Idle)
        || errors.pending.is_empty()
    {
        return;
    }
    let reason = errors
        .pending
        .pop_front()
        .unwrap_or_else(|| panic!("Login error queue lost its reason"));
    errors.window = Some(
        commands
            .spawn_scene_with_error_handler(error_window(*primary, reason))
            .id(),
    );
}

fn dismiss(_: On<Activate>, mut errors: ResMut<ErrorUi>, mut commands: Commands) {
    dismiss_error(&mut errors, &mut commands);
}

pub(super) fn dismiss_error(errors: &mut ErrorUi, commands: &mut Commands) -> bool {
    if let Some(root) = errors.window.take() {
        commands.entity(root).insert(WindowClosePhase::Requested);
        return true;
    }
    false
}

fn on_native_close(
    errors: Res<ErrorUi>,
    mut requests: MessageReader<WindowCloseRequested>,
    mut commands: Commands,
) {
    let Some(root) = errors.window else {
        requests.clear();
        return;
    };
    for request in requests.read() {
        let window = request.window;
        commands.queue(move |world: &mut World| {
            if widgetry_window_target(world, root) == Some(window) {
                world.resource_mut::<ErrorUi>().window = None;
                world.entity_mut(root).insert(WindowClosePhase::Requested);
            }
        });
    }
}

fn error_window(parent: Entity, reason: String) -> impl Scene {
    bsn! {
        Name("LoginErrorWindow")
        @modal(parent, "登录错误", (480, 220), bsn_list! {
            Node {
                width: percent(100),
                padding: UiRect::all(px(24)),
                flex_direction: FlexDirection::Column,
                row_gap: px(22),
            }
            Children [
                Name("LoginErrorReason")
                Text(reason) WidgetryText
                TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }--
                Name("LoginErrorClose")
                @WidgetryButton {
                    @children: {Some(Box::new(bsn_list! {
                        Text("关闭") WidgetryText template(|_| Ok(Pickable::IGNORE))
                    }) as Box<dyn SceneList>)}
                }
                Node {
                    align_self: AlignSelf::FlexEnd,
                    padding: UiRect::horizontal(px(16)),
                    height: px(34),
                    align_items: AlignItems::Center,
                }
                on(dismiss)
            ]
        })
    }
}
