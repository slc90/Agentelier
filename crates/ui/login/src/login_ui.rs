use agentelier_bridge_connection::{AccountState, ConnectionEvent};
use agentelier_ui_runtime::{
    AgentHost, AgentHostSystems, AgentMessage, AppConfig, ConfigFile, ConfirmLoginDirectoryError,
    ConfirmedLoginDirectory, diagnostics, window::fixed_window,
};
use bevy::{
    prelude::*,
    ui::InteractionDisabled,
    ui_widgets::Activate,
    window::{MonitorSelection, PrimaryWindow, WindowPosition},
};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonPlugin},
    file_dialog::{
        WidgetryFileDialog, WidgetryFileDialogAction, WidgetryFileDialogModality,
        WidgetryFileDialogMode, WidgetryFileDialogPlugin, WidgetryFileDialogResult,
        WidgetryFileDialogResultEvent, WidgetryFileDialogWindow,
    },
    scene::WidgetrySceneCommandsExt,
    text::WidgetryText,
};
use tracing::{debug, error};

mod authorization;
mod dialog;
mod errors;

pub struct LoginUiPlugin;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
struct LoginSystems;

#[derive(Component)]
struct LoginEntry;

#[derive(Component)]
struct LoginEntryLabel;

#[derive(Default)]
enum LoginFlow {
    #[default]
    Idle,
    Selecting(Entity),
    DirectoryConfirmed,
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
    }
}

impl LoginUi {
    fn label(&self) -> &'static str {
        match (&self.flow, &self.account) {
            (LoginFlow::Selecting(_), _) => "选择登录目录",
            (LoginFlow::DirectoryConfirmed, _) => "登录目录已确认",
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
}

pub fn login_entry() -> impl Scene {
    bsn! {
        Name("LoginEntry")
        @WidgetryButton {
            @children: {Some(Box::new(bsn_list! {
                Name("LoginEntryLabel")
                template(|_| Ok(LoginEntryLabel))
                Text("正在恢复登录")
                WidgetryText
                template(|_| Ok(Pickable::IGNORE))
            }) as Box<dyn SceneList>)},
        }
        template(|_| Ok(LoginEntry))
        template(|_| Ok(InteractionDisabled))
        Node {
            margin: UiRect::axes(px(8), px(0)),
            min_width: px(68),
            height: px(28),
            padding: UiRect::horizontal(px(10)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
        }
        on(open_directory)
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
    errors: Res<errors::ErrorUi>,
    mut entries: Query<(Entity, Has<InteractionDisabled>), With<LoginEntry>>,
    mut labels: Query<&mut Text, With<LoginEntryLabel>>,
    mut commands: Commands,
) {
    if !ui.is_changed() && !errors.is_changed() {
        return;
    }
    let available = ui.can_open_directory() && !errors.is_busy();
    for (entry, disabled) in &mut entries {
        if available && disabled {
            commands.entity(entry).remove::<InteractionDisabled>();
        } else if !available && !disabled {
            commands.entity(entry).insert(InteractionDisabled);
        }
    }
    for mut label in &mut labels {
        if label.0 != ui.label() {
            label.0 = ui.label().to_owned();
        }
    }
}

fn open_directory(
    _: On<Activate>,
    main: Single<Entity, With<PrimaryWindow>>,
    host: Res<AgentHost>,
    config: Res<AppConfig>,
    errors: Res<errors::ErrorUi>,
    mut ui: ResMut<LoginUi>,
    mut commands: Commands,
) -> Result {
    if host.is_closing() || !ui.can_open_directory() || errors.is_busy() {
        return Ok(());
    }
    let fallback = std::env::current_dir().map_err(diagnostics::operation)?;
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
                    parent: Some(*main),
                    modality: WidgetryFileDialogModality::Modal,
                })},
            }
        })
        .id();
    ui.flow = LoginFlow::Selecting(picker);
    Ok(())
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
            ui.flow = LoginFlow::DirectoryConfirmed;
            confirmed.write(DirectoryConfirmed(directory));
            debug!("登录目录已保存并交付授权流程");
        }
        Err(reason) => {
            error!(%reason, "无法确认登录目录");
            failures.write(DirectorySelectionFailed(reason));
        }
    }
}
