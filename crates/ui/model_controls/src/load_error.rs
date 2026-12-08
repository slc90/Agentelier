use crate::row::address;
use agentelier_ui_agent_host::{AgentHost, AgentHostSystems, ModelDirectory};
use bevy::{prelude::*, text::LineBreak, window::PrimaryWindow};
use bevy_widgetry::{
    message_box::{WidgetryMessageBoxButtons, WidgetryMessageBoxPlugin, widgetry_message_box},
    scene::WidgetrySceneCommandsExt,
    text::WidgetryText,
};

const SCOPE: &str = "models.error";

#[cfg(feature = "brp")]
#[derive(Component)]
struct ModelLoadError;

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryMessageBoxPlugin>() {
        app.add_plugins(WidgetryMessageBoxPlugin);
    }
    app.add_systems(
        Update,
        show.after(AgentHostSystems)
            .run_if(resource_changed::<ModelDirectory>),
    );
    #[cfg(feature = "brp")]
    register(app);
}

fn show(
    directory: Res<ModelDirectory>,
    host: Res<AgentHost>,
    parent: Single<Entity, With<PrimaryWindow>>,
    mut commands: Commands,
) {
    if host.is_closing() {
        return;
    }
    let ModelDirectory::Failed(reason) = &*directory else {
        return;
    };
    let reason = reason.clone();
    let parent = *parent;
    let scene = bsn! {
        Name("ModelDirectoryError")
        @address(SCOPE, "window.root")
        @widgetry_message_box(
            parent, "读取模型列表失败", WidgetryMessageBoxButtons::Ok, Default::default(), bsn_list! {
                Name("ModelDirectoryErrorReason")
                @address(SCOPE, "reason")
                Text(reason) WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }
            }
        )
    };
    #[cfg(feature = "brp")]
    let scene = bsn! { @{scene} template(|_| Ok(ModelLoadError)) };
    commands.spawn_scene_with_error_handler(scene);
}

#[cfg(feature = "brp")]
fn register(app: &mut App) {
    use agentelier_ui_runtime::brp::{
        BrpEntity, BrpError, BrpRegistrationPlugin, Request, register_method,
    };
    use bevy_widgetry::{
        message_box::{WidgetryMessageBox, WidgetryMessageBoxResult},
        window::widgetry_window_target,
    };

    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    app.add_systems(
        Last,
        |dialogs: Query<Entity, Added<ModelLoadError>>, mut commands: Commands| {
            for dialog in &dialogs {
                commands.queue(move |world: &mut World| {
                    if let Some(window) = widgetry_window_target(world, dialog) {
                        world
                            .entity_mut(window)
                            .insert(BrpEntity::new(SCOPE, "window.native"));
                    }
                });
            }
        },
    );
    register_method(
        app,
        "model_error_dismiss",
        "Dismiss the model list error message box. Returns whether it was dismissed.",
        |In(params): Request, world: &mut World| {
            params?;
            let Ok(dialog) = world
                .query_filtered::<Entity, With<ModelLoadError>>()
                .single(world)
            else {
                return Ok(false);
            };
            WidgetryMessageBox::resolve(world, dialog, WidgetryMessageBoxResult::Ok)
                .map_err(BrpError::internal)
        },
    );
}
