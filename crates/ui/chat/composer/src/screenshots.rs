use crate::{
    composer::composer_entity,
    draft_history::{self, DraftHistory},
};
use agentelier_bridge_connection::UserScreenshot;
use agentelier_ui_chat_session::{Chat, screenshot_thumbnail};
use bevy::{input_focus::AcquireFocus, picking::pointer::PointerButton, prelude::*};
use bevy_widgetry::{
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
    scene::WidgetrySceneCommandsExt,
    scroll_area::{ScrollAxis, WidgetryScrollArea},
};
use bevy_widgetry_asset::BuiltinIcon;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Resource, Default)]
pub(super) struct DraftScreenshots(pub Vec<UserScreenshot>);

#[derive(Component)]
struct Strip;

#[derive(Component)]
struct Items;

#[derive(Component)]
struct DraftItem(Uuid);

#[derive(Component)]
pub(super) struct RemoveScreenshot(pub Uuid);

pub(super) fn install(app: &mut App) {
    app.init_resource::<DraftScreenshots>()
        .add_systems(Update, sync_strip);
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
    draft: Res<DraftScreenshots>,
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
    strip.display = if draft.0.is_empty() {
        Display::None
    } else {
        Display::Grid
    };
    let mut previous: HashMap<_, _> = mounted
        .iter()
        .map(|(entity, item)| (item.0, entity))
        .collect();
    let mut ordered = Vec::with_capacity(draft.0.len());
    for image in &draft.0 {
        let id = image.id;
        if let Some(item) = previous.remove(&id) {
            ordered.push(item);
            continue;
        }
        let colors = WidgetryIconColorOverrides {
            normal: WidgetryIconStateColorOverrides {
                foreground: Some(agentelier_ui_theme::CONTROL),
            },
            ..default()
        };
        let thumbnail = screenshot_thumbnail(image.clone());
        let item = commands.spawn_scene_with_error_handler(bsn! {
            template(move |_| Ok(DraftItem(id)))
            Node { flex_shrink: 0.0, min_width: px(18), min_height: px(18), align_items: AlignItems::Center,
                justify_content: JustifyContent::Center }
            Children [
                @thumbnail--
                Name("ChatRemoveScreenshot") template(move |_| Ok(RemoveScreenshot(id)))
                template(|_| Ok(AccessibleLabel::new("移除截图")))
                on(remove_click)
                Node { position_type: PositionType::Absolute, top: px(-4), right: px(-4),
                    width: px(22), height: px(22), align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center, border_radius: BorderRadius::all(percent(50)),
                    border: UiRect::all(px(1)) }
                BackgroundColor(Color::srgb_u8(255, 205, 185))
                template(|_| Ok(BorderColor::all(agentelier_ui_theme::DIVIDER)))
                Children [
                    @WidgetryIcon {
                        @path: {BuiltinIcon::WindowClose.path()},
                        @max_size: {Some(UVec2::splat(16))},
                        @colors: colors
                    }
                    Node { width: px(16), height: px(16), flex_shrink: 0.0 }
                    Pickable::IGNORE
                ]
            ]
        }).id();
        ordered.push(item);
    }
    for removed in previous.into_values() {
        commands.entity(removed).despawn();
    }
    commands.entity(parent).replace_children(&ordered);
}

fn remove_click(
    mut event: On<PointerClick>,
    buttons: Query<&RemoveScreenshot>,
    mut commands: Commands,
) {
    if event.button != PointerButton::Primary {
        return;
    }
    let Ok(button) = buttons.get(event.entity) else {
        return;
    };
    let id = button.0;
    event.propagate(false);
    commands.queue(move |world: &mut World| {
        remove(world, id);
    });
}

pub(super) fn remove(world: &mut World, id: Uuid) -> bool {
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let Some(index) = world
        .resource::<DraftScreenshots>()
        .0
        .iter()
        .position(|image| image.id == id)
    else {
        return false;
    };
    let before = draft_history::capture(world, field);
    world
        .resource_mut::<DraftHistory>()
        .record_confirmation(before);
    world.resource_mut::<DraftScreenshots>().0.remove(index);
    world.resource_mut::<Chat>().clear_draft_feedback();
    true
}
