use super::{LoginFlow, LoginUi, authorization, begin_directory, errors};
use agentelier_bridge_connection::AccountState;
use agentelier_ui_runtime::{
    AgentHost, AppConfig,
    brp::{
        BrpEntity, BrpError, BrpRegistrationPlugin, Request, register_method, track_named_entities,
    },
};
use bevy::{clipboard::Clipboard, prelude::*, window::PrimaryWindow};
use bevy_widgetry::{
    file_dialog::{WidgetryFileDialog, WidgetryFileDialogAction},
    window::widgetry_window_target,
};
use schemars::JsonSchema;
use serde::Serialize;

const DIRECTORY: &str = "login.directory";
const AUTHORIZATION: &str = "login.authorization";
const ERROR: &str = "login.error";

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(app, "main", &[("LoginEntry", "login.entry")]);
    track_named_entities(
        app,
        DIRECTORY,
        &[
            ("LoginDirectoryPicker", "window.root"),
            ("FileDialogPath", "path"),
            ("FileDialogSearch", "search"),
            ("FileDialogEntries", "entries"),
            ("FileDialogSidebar", "locations"),
            ("FileDialogStatus", "status"),
            ("FileDialogBack", "back"),
            ("FileDialogForward", "forward"),
            ("FileDialogUp", "up"),
            ("FileDialogRefresh", "refresh"),
            ("FileDialogConfirm", "confirm"),
            ("FileDialogCancel", "cancel"),
        ],
    );
    track_named_entities(
        app,
        AUTHORIZATION,
        &[
            ("BrowserAuthorizationWindow", "window.root"),
            ("AuthorizationStatus", "status"),
            ("AuthorizationLink", "link"),
            ("AuthorizationCopy", "copy"),
        ],
    );
    track_named_entities(
        app,
        ERROR,
        &[
            ("LoginErrorWindow", "window.root"),
            ("LoginErrorReason", "reason"),
            ("LoginErrorClose", "dismiss"),
        ],
    );
    app.add_systems(Last, track_windows);
    register_method(
        app,
        "login_state",
        "Read the account and login flow states, including whether the directory picker can be opened.",
        state,
    );
    register_method(
        app,
        "login_open_directory",
        "Open the login credential directory picker when allowed. Returns whether it was opened.",
        open_directory,
    );
    register_method(
        app,
        "login_confirm_directory",
        "Confirm the active picker's current directory selection, which can start browser authorization. Returns whether the picker accepted the action.",
        confirm_directory,
    );
    register_method(
        app,
        "login_cancel_directory",
        "Cancel the active login directory picker. Returns whether the picker accepted the action.",
        cancel_directory,
    );
    register_method(
        app,
        "login_copy_authorization_link",
        "Copy the current browser authorization link to the clipboard. Returns whether the copy succeeded.",
        copy_link,
    );
    register_method(
        app,
        "login_cancel_authorization",
        "Close the authorization window and request cancellation. Returns whether the window was closed.",
        cancel_authorization,
    );
    register_method(
        app,
        "login_dismiss_error",
        "Dismiss the current login error dialog. Returns whether dismissal was requested.",
        dismiss_error,
    );
}

fn track_windows(
    roots: Query<(Entity, &Name), Or<(Added<Name>, Added<UiTargetCamera>)>>,
    mut commands: Commands,
) {
    for (root, name) in &roots {
        let scope = match name.as_str() {
            "LoginDirectoryPicker" => DIRECTORY,
            "BrowserAuthorizationWindow" => AUTHORIZATION,
            "LoginErrorWindow" => ERROR,
            "AvatarPopup" => "avatar.popup",
            "AvatarPicker" => "avatar.picker",
            "AvatarEditor" => "avatar.editor",
            _ => continue,
        };
        commands.queue(move |world: &mut World| {
            if let Some(native) = widgetry_window_target(world, root) {
                world
                    .entity_mut(native)
                    .insert(BrpEntity::new(scope, "window.native"));
            }
        });
    }
}

#[derive(Serialize, JsonSchema)]
struct LoginState {
    account: &'static str,
    flow: &'static str,
    can_open_directory: bool,
}

fn state(
    In(params): Request,
    ui: Res<LoginUi>,
    errors: Res<errors::ErrorUi>,
    host: Res<AgentHost>,
    phase: Query<&authorization::Phase>,
) -> Result<LoginState, BrpError> {
    params?;
    let account = match &ui.account {
        None => "restoring",
        Some(AccountState::SignedOut) => "signed_out",
        Some(AccountState::SignedIn(_)) => "signed_in",
        Some(AccountState::Unavailable(_)) => "unavailable",
    };
    let flow = match ui.flow {
        LoginFlow::Idle => "idle",
        LoginFlow::Selecting(_) => "selecting_directory",
        LoginFlow::DirectoryConfirmed => "directory_confirmed",
        LoginFlow::Authorizing { window: None, .. } => "cancelling_authorization",
        LoginFlow::Authorizing {
            window: Some(root), ..
        } => match phase.get(root) {
            Ok(authorization::Phase::Waiting(_)) => "waiting_for_browser",
            _ => "preparing_browser_authorization",
        },
    };
    Ok(LoginState {
        account,
        flow,
        can_open_directory: !host.is_closing() && ui.can_open_directory() && !errors.is_busy(),
    })
}

fn open_directory(
    In(params): Request,
    main: Single<Entity, With<PrimaryWindow>>,
    host: Res<AgentHost>,
    config: Res<AppConfig>,
    errors: Res<errors::ErrorUi>,
    mut ui: ResMut<LoginUi>,
    mut commands: Commands,
) -> Result<bool, BrpError> {
    params?;
    begin_directory(*main, &host, &config, &errors, &mut ui, &mut commands)
        .map_err(BrpError::internal)
}

fn confirm_directory(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    if world.resource::<AgentHost>().is_closing() {
        return Ok(false);
    }
    directory_action(world, WidgetryFileDialogAction::Confirm)
}

fn cancel_directory(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    directory_action(world, WidgetryFileDialogAction::Cancel)
}

fn directory_action(world: &mut World, action: WidgetryFileDialogAction) -> Result<bool, BrpError> {
    let LoginFlow::Selecting(picker) = world.resource::<LoginUi>().flow else {
        return Ok(false);
    };
    WidgetryFileDialog::apply(world, picker, action).map_err(BrpError::internal)
}

fn copy_link(
    In(params): Request,
    ui: Res<LoginUi>,
    phase: Query<&authorization::Phase>,
    mut status: Query<&mut Text, With<authorization::Status>>,
    mut clipboard: ResMut<Clipboard>,
) -> Result<bool, BrpError> {
    params?;
    Ok(authorization::copy_authorization_link(
        &ui,
        &phase,
        &mut status,
        &mut clipboard,
    ))
}

fn cancel_authorization(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(authorization::cancel_authorization(world))
}

fn dismiss_error(
    In(params): Request,
    mut errors: ResMut<errors::ErrorUi>,
    mut commands: Commands,
) -> Result<bool, BrpError> {
    params?;
    Ok(errors::dismiss_error(&mut errors, &mut commands))
}
