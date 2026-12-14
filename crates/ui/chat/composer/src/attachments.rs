use crate::{
    composer::composer_entity,
    draft_history::{self, DraftHistory},
};
use agentelier_ui_chat_session::{Chat, DraftAttachments, screenshot_thumbnail};
use agentelier_ui_shell::flat_button::{flat_button_scene, flat_colors};
use bevy::{
    input_focus::{AcquireFocus, tab_navigation::TabIndex},
    prelude::*,
    ui_widgets::Activate,
};
use bevy_widgetry::{
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
    scene::WidgetrySceneCommandsExt,
    scroll_area::{ScrollAxis, WidgetryScrollArea},
    text_field::WidgetryTextFieldHeadless,
};
use bevy_widgetry_asset::BuiltinIcon;
use std::collections::HashMap;
use uuid::Uuid;

mod documents;
#[cfg(feature = "brp")]
pub(super) use documents::{DocumentAction, edit_document};

#[derive(Component)]
struct Strip;

#[derive(Component)]
struct Items;

#[derive(Component)]
struct DraftItem(Uuid);

#[derive(Component)]
struct AttachmentButton;

#[derive(Component)]
pub(super) struct RemoveScreenshot(pub Uuid);

pub(super) fn install(app: &mut App) {
    app.init_resource::<DraftAttachments>()
        .add_systems(Update, (sync_strip, documents::refresh))
        .add_systems(PostUpdate, keep_editor_selection);
}

fn keep_editor_selection(buttons: Query<Entity, Added<AttachmentButton>>, mut commands: Commands) {
    // Even a negative TabIndex takes pointer focus on press. The editor
    // would collapse its selection before the button activates on release.
    for button in &buttons {
        commands.entity(button).remove::<TabIndex>();
    }
}

fn editor_action() -> impl Scene {
    bsn! { template(|_| Ok(AttachmentButton)) on(keep_focus) }
}

pub(super) fn strip() -> impl Scene {
    bsn! {
        Name("ChatDraftScreenshots") template(|_| Ok(Strip))
        on(keep_focus)
        @WidgetryScrollArea {
            @axis: ScrollAxis::Horizontal,
            @children: bsn_list! {
                template(|_| Ok(Items))
                Node { align_items: AlignItems::Center, column_gap: px(10), flex_shrink: 0.0,
                    padding: UiRect::all(px(5)) }
            }
        }
        Node { width: percent(100), height: px(116), display: Display::None, flex_shrink: 0.0 }
    }
}

fn keep_focus(mut event: On<AcquireFocus>) {
    event.propagate(false);
}

fn sync_strip(
    draft: Res<DraftAttachments>,
    mut strips: Query<&mut Node, With<Strip>>,
    items: Query<(Entity, Ref<Items>)>,
    mounted: Query<(Entity, &DraftItem)>,
    mut commands: Commands,
) {
    let Ok((parent, items)) = items.single() else {
        return;
    };
    if !draft.is_changed() && !items.is_added() {
        return;
    }
    let Ok(mut strip) = strips.single_mut() else {
        return;
    };
    strip.display = if draft.is_empty() {
        Display::None
    } else {
        Display::Grid
    };
    let mut previous: HashMap<_, _> = mounted
        .iter()
        .map(|(entity, item)| (item.0, entity))
        .collect();
    let mut ordered = Vec::with_capacity(draft.screenshots.len() + draft.documents.len());
    for image in &draft.screenshots {
        let id = image.id;
        if let Some(item) = previous.remove(&id) {
            ordered.push(item);
            continue;
        }
        let thumbnail = screenshot_thumbnail(image.clone());
        let item = commands.spawn_scene_with_error_handler(bsn! {
            template(move |_| Ok(DraftItem(id)))
            Node { flex_shrink: 0.0, min_width: px(18), min_height: px(18), align_items: AlignItems::Center,
                justify_content: JustifyContent::Center }
            Children [
                @thumbnail--
                Name("ChatRemoveScreenshot") template(move |_| Ok(RemoveScreenshot(id)))
                template(|_| Ok(AccessibleLabel::new("移除截图")))
                @remove_button()
                Node { position_type: PositionType::Absolute, top: px(-4), right: px(-4) }
                on(remove_click)
            ]
        }).id();
        ordered.push(item);
    }
    for document in &draft.documents {
        let id = document.id;
        let item = previous.remove(&id).unwrap_or_else(|| {
            commands
                .spawn_scene_with_error_handler(documents::card(document))
                .id()
        });
        ordered.push(item);
    }
    for removed in previous.into_values() {
        commands.entity(removed).despawn();
    }
    commands.entity(parent).replace_children(&ordered);
}

fn remove_button() -> impl Scene {
    let colors = WidgetryIconColorOverrides {
        normal: WidgetryIconStateColorOverrides {
            foreground: Some(agentelier_ui_theme::CONTROL),
        },
        ..default()
    };
    let button = flat_colors(
        Color::srgb_u8(255, 205, 185),
        Color::srgb_u8(255, 224, 207),
        Color::srgb_u8(242, 178, 168),
    );
    bsn! {
        @flat_button_scene(JustifyContent::Center, bsn_list! {
            @WidgetryIcon {
                @path: {BuiltinIcon::WindowClose.path()},
                @max_size: {Some(UVec2::splat(16))},
                @colors: colors
            }
            Node { width: px(16), height: px(16), flex_shrink: 0.0 }
            Pickable::IGNORE
        }, button)
        @editor_action()
        Node { width: px(24), height: px(24), min_height: px(24), padding: UiRect::ZERO,
            border_radius: BorderRadius::all(percent(50)), border: UiRect::ZERO }
    }
}

fn remove_click(event: On<Activate>, buttons: Query<&RemoveScreenshot>, mut commands: Commands) {
    let Ok(button) = buttons.get(event.entity) else {
        return;
    };
    let id = button.0;
    commands.queue(move |world: &mut World| {
        remove(world, id);
    });
}

pub(super) fn remove(world: &mut World, id: Uuid) -> bool {
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let Some(index) = world
        .resource::<DraftAttachments>()
        .screenshots
        .iter()
        .position(|image| image.id == id)
    else {
        return false;
    };
    let before = draft_history::capture(world, field);
    world
        .resource_mut::<DraftHistory>()
        .record_confirmation(before);
    world
        .resource_mut::<DraftAttachments>()
        .screenshots
        .remove(index);
    world.resource_mut::<Chat>().clear_draft_feedback();
    focus_composer(world, field);
    true
}

fn focus_composer(world: &mut World, field: Entity) {
    WidgetryTextFieldHeadless::focus_in_world(world, field)
        .unwrap_or_else(|error| panic!("Cannot return focus to composer: {error}"));
}
