use agentelier_bridge_connection::{AccountState, ConnectionEvent};
use agentelier_ui_agent_host::{AgentHost, AgentHostSystems, AgentMessage};
use agentelier_ui_avatar::{AvatarAccess, avatar_access_from};
use agentelier_ui_config::{
    AppConfig, ConfigFile, ConfirmLoginDirectoryError, ConfirmedLoginDirectory,
};
use agentelier_ui_runtime::{diagnostics, window::fixed_window};
use bevy::{
    prelude::*,
    ui::InteractionDisabled,
    ui_widgets::Activate,
    window::{MonitorSelection, PrimaryWindow, WindowPosition},
};
use bevy_widgetry::{
    button::WidgetryButtonPlugin,
    file_dialog::{
        WidgetryFileDialog, WidgetryFileDialogAction, WidgetryFileDialogModality,
        WidgetryFileDialogMode, WidgetryFileDialogPlugin, WidgetryFileDialogResult,
        WidgetryFileDialogResultEvent, WidgetryFileDialogWindow,
    },
    scene::WidgetrySceneCommandsExt,
};
use tracing::{debug, error};

mod authorization;
#[cfg(feature = "brp")]
mod brp;
mod errors;

pub struct LoginUiPlugin;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
struct LoginSystems;

#[derive(Component)]
struct LoginEntry;

#[derive(Default)]
enum LoginFlow {
    #[default]
    Idle,
    Selecting(Entity),
    DirectoryConfirmed,
    CheckingCredentials {
        operation_id: u64,
    },
    Authorizing {
        operation_id: u64,
        window: Option<Entity>,
    },
}

#[derive(Resource, Default)]
struct LoginUi {
    account: Option<AccountState>,
    flow: LoginFlow,
}

#[derive(Message)]
struct DirectoryConfirmed(ConfirmedLoginDirectory);

#[derive(Message)]
struct DirectorySelectionFailed(ConfirmLoginDirectoryError);

impl Plugin for LoginUiPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(WidgetryFileDialogPlugin);
        if !app.is_plugin_added::<WidgetryButtonPlugin>() {
            app.add_plugins(WidgetryButtonPlugin);
        }
        app.init_resource::<LoginUi>()
            .add_message::<DirectoryConfirmed>()
            .add_message::<DirectorySelectionFailed>()
            .add_systems(Update, cancel_directory_on_shutdown.after(AgentHostSystems))
            .add_observer(directory_selected);
        authorization::install(app);
        errors::install(app);
        avatar_access_from(app, avatar_access);
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}

impl LoginUi {
    fn label(&self) -> &'static str {
        match (&self.flow, &self.account) {
            (LoginFlow::Selecting(_), _) => "选择登录目录",
            (LoginFlow::DirectoryConfirmed, _) => "登录目录已确认",
            (LoginFlow::CheckingCredentials { .. }, _) => "正在检查已有凭据",
            (
                LoginFlow::Authorizing {
                    window: Some(_), ..
                },
                _,
            ) => "浏览器授权",
            (LoginFlow::Authorizing { window: None, .. }, _) => "等待登录结束",
            (LoginFlow::Idle, None) => "正在恢复登录",
            (LoginFlow::Idle, Some(AccountState::SignedOut)) => "登录",
            (LoginFlow::Idle, Some(AccountState::SignedIn(_))) => "已登录",
            (LoginFlow::Idle, Some(AccountState::Unavailable(_))) => "重新登录",
        }
    }

    fn can_open_directory(&self) -> bool {
        matches!(self.flow, LoginFlow::Idle)
            && matches!(
                self.account,
                Some(AccountState::SignedOut | AccountState::Unavailable(_))
            )
    }

    fn is_signed_in(&self) -> bool {
        matches!(self.account, Some(AccountState::SignedIn(_)))
    }

    fn can_open_avatar(&self) -> bool {
        matches!(self.flow, LoginFlow::Idle) && self.is_signed_in()
    }
}

fn avatar_access(world: &World) -> AvatarAccess {
    let ui = world.resource::<LoginUi>();
    if !ui.is_signed_in() {
        return AvatarAccess::Unavailable;
    }
    if ui.can_open_avatar()
        && !world.resource::<AgentHost>().is_closing()
        && !world.resource::<errors::ErrorUi>().is_busy()
    {
        AvatarAccess::Edit
    } else {
        AvatarAccess::View
    }
}

pub fn login_entry(button: impl Scene) -> impl Scene {
    bsn! {
        @{button}
        Name("LoginEntry")
        template(|_| Ok(AccessibleLabel::new("正在恢复登录")))
        template(|_| Ok(LoginEntry))
        template(|_| Ok(InteractionDisabled))
        Node { margin: UiRect::axes(px(8), px(0)) }
        on(activate_entry)
    }
}

fn receive_account(mut messages: MessageReader<AgentMessage>, mut ui: ResMut<LoginUi>) {
    for AgentMessage(message) in messages.read() {
        if let ConnectionEvent::Restored(account) | ConnectionEvent::AccountChanged(account) =
            message
        {
            ui.account = Some(account.clone());
        }
    }
}

fn sync_entry(
    ui: Res<LoginUi>,
    host: Res<AgentHost>,
    errors: Res<errors::ErrorUi>,
    entries: Query<(Entity, Has<InteractionDisabled>, &AccessibleLabel), With<LoginEntry>>,
    mut commands: Commands,
) {
    if !ui.is_changed() && !errors.is_changed() && !host.is_changed() {
        return;
    }
    let available = !host.is_closing()
        && !errors.is_busy()
        && (ui.can_open_directory() || ui.can_open_avatar());
    for (entry, disabled, label) in &entries {
        if available && disabled {
            commands.entity(entry).remove::<InteractionDisabled>();
        } else if !available && !disabled {
            commands.entity(entry).insert(InteractionDisabled);
        }
        if label.0 != ui.label() {
            commands
                .entity(entry)
                .insert(AccessibleLabel::new(ui.label()));
        }
    }
}

fn activate_entry(
    _: On<Activate>,
    main: Single<Entity, With<PrimaryWindow>>,
    host: Res<AgentHost>,
    config: Res<AppConfig>,
    errors: Res<errors::ErrorUi>,
    mut ui: ResMut<LoginUi>,
    mut commands: Commands,
) -> Result {
    if ui.is_signed_in() {
        commands.queue(|world: &mut World| {
            agentelier_ui_avatar::open_popup(world);
        });
        return Ok(());
    }
    begin_directory(*main, &host, &config, &errors, &mut ui, &mut commands)
        .map(drop)
        .map_err(diagnostics::operation)
}

fn begin_directory(
    main: Entity,
    host: &AgentHost,
    config: &AppConfig,
    errors: &errors::ErrorUi,
    ui: &mut LoginUi,
    commands: &mut Commands,
) -> std::io::Result<bool> {
    if host.is_closing() || !ui.can_open_directory() || errors.is_busy() {
        return Ok(false);
    }
    let fallback = std::env::current_dir()?;
    let initial = config
        .login_directory()
        .map_or_else(|| fallback.clone(), ToOwned::to_owned);
    let picker = commands
        .spawn_scene_with_error_handler(bsn! {
            Name("LoginDirectoryPicker")
            @WidgetryFileDialog {
                @mode: {WidgetryFileDialogMode::PickDirectory},
                @initial_directory: {Some(initial)},
                @fallback_directory: {Some(fallback)},
                @window: {Some(WidgetryFileDialogWindow {
                    native: fixed_window(Window {
                        title: "选择登录凭据目录".into(),
                        position: WindowPosition::Centered(MonitorSelection::Current),
                        ..WidgetryFileDialogWindow::default().native
                    }),
                    parent: Some(main),
                    modality: WidgetryFileDialogModality::Modal,
                })},
            }
        })
        .id();
    ui.flow = LoginFlow::Selecting(picker);
    Ok(true)
}

fn cancel_directory_on_shutdown(host: Res<AgentHost>, ui: Res<LoginUi>, mut commands: Commands) {
    if host.is_closing()
        && let LoginFlow::Selecting(picker) = ui.flow
    {
        WidgetryFileDialog::queue(&mut commands, picker, WidgetryFileDialogAction::Cancel);
    }
}

fn directory_selected(
    result: On<WidgetryFileDialogResultEvent>,
    host: Res<AgentHost>,
    mut ui: ResMut<LoginUi>,
    mut config: ResMut<AppConfig>,
    config_file: Res<ConfigFile>,
    mut confirmed: MessageWriter<DirectoryConfirmed>,
    mut failures: MessageWriter<DirectorySelectionFailed>,
) {
    if !matches!(ui.flow, LoginFlow::Selecting(picker) if picker == result.entity) {
        return;
    }
    ui.flow = LoginFlow::Idle;
    let path = match &result.result {
        WidgetryFileDialogResult::Directory(path) => path,
        WidgetryFileDialogResult::Cancelled => return,
        _ => panic!("Login directory picker returned a non-directory result"),
    };
    if host.is_closing() {
        return;
    }
    match config.confirm_login_directory(&config_file, path.clone()) {
        Ok(directory) => {
            host.sync_api_directory(&config);
            ui.flow = LoginFlow::DirectoryConfirmed;
            confirmed.write(DirectoryConfirmed(directory));
            debug!("登录目录已保存并交付登录流程");
        }
        Err(reason) => {
            match &reason {
                ConfirmLoginDirectoryError::Directory(_) => error!(%reason, "无法确认登录目录"),
                ConfirmLoginDirectoryError::Save {
                    path,
                    stage,
                    source,
                } => error!(
                    %reason,
                    config_path = %path.display(),
                    stage = *stage,
                    error = %source,
                    error_kind = ?source.kind(),
                    os_error = source.raw_os_error(),
                    "无法确认登录目录"
                ),
            }
            failures.write(DirectorySelectionFailed(reason));
        }
    }
}
