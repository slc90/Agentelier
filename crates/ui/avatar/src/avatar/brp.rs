use super::{AvatarUi, Crop, Edit, Picture, Popup, READING, SAVING, SaveStatus, Selection, Stage};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, Request, register_method, track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::window::widgetry_window_target;
use schemars::JsonSchema;
use serde::Serialize;

pub(super) fn install(app: &mut App) {
    app.add_systems(Last, track_windows);
    track_named_entities(app, "main", &[("TitleAvatarImage", "avatar.image")]);
    track_named_entities(
        app,
        "avatar.popup",
        &[
            ("AvatarPopup", "window.root"),
            ("AvatarChoose", "choose"),
            ("AvatarPopupFeedback", "status"),
            ("PopupAvatarImage", "image"),
        ],
    );
    track_named_entities(app, "avatar.picker", &[("AvatarPicker", "window.root")]);
    track_named_entities(
        app,
        "avatar.editor",
        &[
            ("AvatarEditor", "window.root"),
            ("AvatarOriginal", "original"),
            ("AvatarSelection", "selection"),
            ("AvatarZoom", "zoom"),
            ("AvatarPreview", "preview"),
            ("AvatarEditorFeedback", "status"),
            ("AvatarSave", "save"),
            ("AvatarCancel", "cancel"),
        ],
    );
    register_method(
        app,
        "avatar_open",
        "Open the avatar popup for the signed-in account.",
        open,
    );
    register_method(
        app,
        "avatar_choose",
        "Open the local image picker from the avatar popup.",
        choose,
    );
    register_method(
        app,
        "avatar_save",
        "Save the current avatar crop and original image.",
        save,
    );
    register_method(
        app,
        "avatar_cancel_edit",
        "Discard the draft and close the avatar editor.",
        cancel,
    );
    register_method(
        app,
        "avatar_state",
        "Read the avatar workflow, feedback and crop geometry.",
        state,
    );
}

fn open(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(super::open_popup(world))
}

fn choose(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(super::choose(world))
}

fn save(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(super::save(world))
}

fn cancel(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(super::cancel_edit(world))
}

#[derive(Serialize, JsonSchema)]
struct AvatarState {
    stage: &'static str,
    feedback: Option<String>,
    can_choose: bool,
    applied: Option<CropGeometry>,
    draft: Option<CropGeometry>,
}

#[derive(Serialize, JsonSchema)]
struct CropGeometry {
    pixels: [u32; 2],
    center: [f32; 2],
    zoom: f32,
    min: [f32; 2],
    max: [f32; 2],
}

fn geometry(picture: &Picture, crop: Crop) -> CropGeometry {
    let area = crop.area(picture.pixels);
    CropGeometry {
        pixels: picture.pixels.to_array(),
        center: crop.center.to_array(),
        zoom: crop.zoom,
        min: area.min.to_array(),
        max: area.max.to_array(),
    }
}

fn state(In(params): Request, world: &mut World) -> Result<AvatarState, BrpError> {
    params?;
    let draft = world
        .query::<&Selection>()
        .single(world)
        .ok()
        .map(|selection| geometry(&selection.picture, selection.crop));
    let ui = world.resource::<AvatarUi>();
    let (stage, feedback) = match ui.popup.as_ref().map(|Popup { stage, .. }| stage) {
        None => ("closed", None),
        Some(Stage::Ready(error)) => ("ready", error.clone()),
        Some(Stage::Picking(_)) => ("picking", None),
        Some(Stage::Reading(_)) => ("reading", Some(READING.into())),
        Some(Stage::Editing(Edit {
            status: SaveStatus::Ready(error),
            ..
        })) => ("editing", error.clone()),
        Some(Stage::Editing(Edit {
            status: SaveStatus::Saving(_),
            ..
        })) => ("saving", Some(SAVING.into())),
    };
    Ok(AvatarState {
        stage,
        feedback,
        can_choose: super::available(world) && stage == "ready",
        applied: ui
            .applied
            .as_ref()
            .map(|applied| geometry(&applied.picture, applied.crop)),
        draft: draft.filter(|_| matches!(stage, "editing" | "saving")),
    })
}

fn track_windows(
    roots: Query<(Entity, &Name), Or<(Added<Name>, Added<UiTargetCamera>)>>,
    mut commands: Commands,
) {
    for (root, name) in &roots {
        let scope = match name.as_str() {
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
