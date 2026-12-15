use agentelier_ui_chat_session::{
    Chat, DraftAttachment, DraftAttachments, DraftFile, FileSnapshot, address_scene,
    screenshot_thumbnail,
};
use agentelier_ui_shell::flat_button::{flat_button_scene, flat_colors};
use agentelier_ui_theme::secondary_button;
use bevy::{
    input_focus::{AcquireFocus, tab_navigation::TabIndex},
    prelude::*,
    ui_widgets::Activate,
};
use bevy_widgetry::text::WidgetryText;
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
pub(super) use documents::{AttachmentAction, edit_attachment};

#[derive(Component)]
struct Strip;

#[derive(Component)]
struct Items;

#[derive(Component)]
struct DraftItem {
    id: Uuid,
    pending: Option<DraftFile>,
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<DraftAttachments>()
        .add_systems(Update, sync_strip)
        .add_systems(PostUpdate, keep_editor_selection);
}

fn keep_editor_selection(
    controls: Query<Entity, Added<TabIndex>>,
    parents: Query<&ChildOf>,
    items: Query<(), With<Items>>,
    mut commands: Commands,
) {
    // Even a negative TabIndex takes pointer focus on press. The editor
    // would collapse its selection before the button activates on release.
    for control in &controls {
        if parents
            .iter_ancestors(control)
            .any(|parent| items.contains(parent))
        {
            commands
                .entity(control)
                .remove::<TabIndex>()
                .observe(keep_focus);
        }
    }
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
    mut chat: ResMut<Chat>,
    mut strips: Query<&mut Node, With<Strip>>,
    items: Query<(Entity, Ref<Items>)>,
    mounted: Query<(Entity, &DraftItem)>,
    mut commands: Commands,
) {
    let Ok((parent, items)) = items.single() else {
        return;
    };
    if !draft.is_changed()
        && !items.is_added()
        && !mounted.iter().any(|(_, item)| {
            item.pending
                .as_ref()
                .is_some_and(|file| file.data.get().is_some())
        })
    {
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
        .map(|(entity, item)| (item.id, (entity, item.pending.is_some())))
        .collect();
    let mut ordered = Vec::with_capacity(draft.items.len());
    for attachment in &draft.items {
        let id = attachment.id();
        let pending = attachment
            .file()
            .filter(|file| file.data.get().is_none())
            .cloned();
        if let Some((item, was_pending)) = previous.remove(&id) {
            if pending.is_some() == was_pending {
                ordered.push(item);
                continue;
            }
            commands.entity(item).despawn();
        }
        if pending.is_none()
            && let Some(file) = attachment.file()
            && chat.showing_draft_feedback()
            && chat.feedback() == file.loading_notice()
        {
            chat.clear_draft_feedback();
        }
        let mut item = match attachment {
            DraftAttachment::Screenshot(image) => {
                let thumbnail = screenshot_thumbnail(image.clone());
                commands.spawn_scene_with_error_handler(bsn! {
                    Node { flex_shrink: 0.0, min_width: px(18), min_height: px(18), align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center }
                    Children [
                        @thumbnail--
                        @remove_button(id, format!("screenshot/{id}"), "移除截图")
                        Node { position_type: PositionType::Absolute, top: px(-4), right: px(-4) }
                    ]
                })
            }
            DraftAttachment::File(file) => match file.data.get() {
                Some(Ok(FileSnapshot::Image(image))) => {
                    let address = format!("image/{id}");
                    let remove = remove_button(id, address.clone(), "移除图片");
                    let path = path_button(id, address.clone());
                    let thumbnail = screenshot_thumbnail(image.clone());
                    let name = file.filename.clone();
                    commands.spawn_scene_with_error_handler(bsn! {
                        Name("ChatDraftImage")
                        @address_scene(address)
                        template(move |_| Ok(AccessibleLabel::new(name.clone())))
                        Node { flex_shrink: 0.0, min_height: px(92), align_items: AlignItems::Center, column_gap: px(6) }
                        Children [
                            @thumbnail--
                            Node { height: px(92), flex_direction: FlexDirection::Column,
                                align_items: AlignItems::FlexEnd, justify_content: JustifyContent::SpaceBetween }
                            Children [ @remove-- @path ]
                        ]
                    })
                }
                _ => commands.spawn_scene_with_error_handler(documents::card(file)),
            },
        };
        ordered.push(item.insert(DraftItem { id, pending }).id());
    }
    for (removed, _) in previous.into_values() {
        commands.entity(removed).despawn();
    }
    commands.entity(parent).replace_children(&ordered);
}

fn remove_button(id: Uuid, address: String, label: &'static str) -> impl Scene {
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
        Name("ChatRemoveAttachment")
        template(move |_| Ok(AccessibleLabel::new(label)))
        @address_scene(format!("{address}/remove"))
        on(move |_: On<Activate>, mut commands: Commands| {
            commands.queue(move |world: &mut World| { documents::edit_attachment(world, id, documents::AttachmentAction::Remove); });
        })
        @flat_button_scene(JustifyContent::Center, bsn_list! {
            @WidgetryIcon {
                @path: {BuiltinIcon::WindowClose.path()},
                @max_size: {Some(UVec2::splat(16))},
                @colors: colors
            }
            Node { width: px(16), height: px(16), flex_shrink: 0.0 }
            Pickable::IGNORE
        }, button)
        Node { width: px(24), height: px(24), min_height: px(24), padding: UiRect::ZERO,
            border_radius: BorderRadius::all(percent(50)), border: UiRect::ZERO }
    }
}

fn path_button(id: Uuid, address: String) -> impl Scene {
    bsn! {
        Name("ChatAttachmentPath")
        @address_scene(format!("{address}/path"))
        @secondary_button(bsn_list! {Text("仅路径") WidgetryText TextFont { font_size: FontSize::Px(15.0) }})
        Node { padding: UiRect::axes(px(9), px(3)), flex_shrink: 0.0 }
        on(move |_: On<Activate>, mut commands: Commands| {
            commands.queue(move |world: &mut World| { documents::edit_attachment(world, id, documents::AttachmentAction::Path); });
        })
    }
}

fn focus_composer(world: &mut World, field: Entity) {
    WidgetryTextFieldHeadless::focus_in_world(world, field)
        .unwrap_or_else(|error| panic!("Cannot return focus to composer: {error}"));
}
