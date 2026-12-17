use crate::{
    completion::ComposerCompletion,
    composer::composer_entity,
    draft_files::DraftFiles,
    draft_history::{self, DraftHistory},
    file_paste,
};
use agentelier_bridge_connection::{StickerPlacement, UserScreenshot};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_session::{
    Chat, Composer, DraftAttachment, DraftAttachments, STICKER_SPACE, address_scene,
};
use agentelier_ui_shell::flat_button::{flat_button, flat_button_scene, flat_colors};
use agentelier_ui_theme::{HOVER, PRESSED, SELECTED, Wash, surface};
use base64::{Engine, engine::general_purpose::STANDARD};
use bevy::{
    input_focus::AcquireFocus,
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    text::{EditableText, EditableTextSystems},
    ui_widgets::Activate,
    window::RequestRedraw,
};
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt, text::WidgetryText, text_field::WidgetryTextFieldHeadless,
};
use uuid::Uuid;

#[derive(Component)]
pub(super) struct Controls;
#[derive(Component)]
struct Panel;
#[derive(Component)]
struct Choice(UserScreenshot);
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Mode {
    #[default]
    Inline,
    Block,
}
#[derive(Clone, Copy)]
enum Action {
    Toggle,
    Mode(Mode),
    Previous,
    Next,
    Collect,
}
#[derive(Default, Resource)]
struct Picker {
    open: bool,
    mode: Mode,
    previous: Vec<usize>,
    offset: usize,
    next: Option<usize>,
    loading: Option<Task<Result<Page, String>>>,
    choices: Vec<(UserScreenshot, Handle<Image>)>,
    notice: String,
}
struct Page {
    items: Vec<(UserScreenshot, Image)>,
    next: Option<usize>,
    notice: String,
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<Picker>()
        .add_systems(Update, (finish, display).chain())
        .add_systems(
            PostUpdate,
            place
                .after(EditableTextSystems)
                .after(bevy::ui::UiSystems::PostLayout),
        );
}
pub(super) fn close(world: &mut World) {
    world.resource_mut::<Picker>().open = false;
}
fn preserve(mut event: On<AcquireFocus>) {
    event.propagate(false);
}

pub(super) fn toggle() -> impl Scene {
    bsn! { Node { flex_shrink: 0.0 } template(|_| Ok(Controls)) on(preserve) Children [@control("☺ 表情", "toggle", Action::Toggle, false)] }
}
pub(super) fn panel() -> impl Scene {
    bsn! { Name("ChatStickerPanel") template(|_|Ok(Panel)) template(|_|Ok(Controls)) on(preserve)
        @address_scene("stickers/panel".to_owned())
        Node{display:Display::None,width:percent(100),padding:UiRect::all(px(6)),flex_direction:FlexDirection::Column,row_gap:px(4),border_radius:BorderRadius::all(px(12))}
        BackgroundColor(agentelier_ui_theme::DIALOG) @surface(Wash::Glaze)
    }
}
fn control(label: &'static str, key: &'static str, action: Action, selected: bool) -> impl Scene {
    let colors = flat_colors(
        if selected { SELECTED } else { Color::NONE },
        HOVER,
        PRESSED,
    );
    bsn! { Name("ChatStickerControl") @address_scene(format!("stickers/{key}"))
        template(move |_|Ok(AccessibleLabel::new(label)))
        @flat_button_scene(JustifyContent::Center,bsn_list!{Text(label) WidgetryText Pickable::IGNORE TextFont{font_size:FontSize::Px(16.0)}},colors)
        Node{width:Val::Auto,height:px(32),min_height:px(32),padding:UiRect::axes(px(8),px(2)),border_radius:BorderRadius::all(px(9))}
        on(move |_:On<Activate>,mut commands:Commands|commands.queue(move |world:&mut World|act(world,action)))
    }
}
fn act(world: &mut World, action: Action) {
    let host = world.resource::<AgentHost>();
    if host.is_closing() {
        return;
    }
    let space = host.collection();
    let mut state = world.resource_mut::<Picker>();
    let mut save = None;
    match action {
        Action::Toggle => {
            state.open = !state.open;
            if !state.open || state.loading.is_some() {
                return;
            }
            state.offset = 0;
            state.previous.clear();
        }
        Action::Mode(mode) => {
            state.mode = mode;
            return;
        }
        _ if state.loading.is_some() => return,
        Action::Previous => {
            let Some(offset) = state.previous.pop() else {
                return;
            };
            state.offset = offset;
        }
        Action::Next => {
            let Some(next) = state.next else { return };
            let current = state.offset;
            state.previous.push(current);
            state.offset = next;
        }
        Action::Collect => match file_paste::clipboard_image() {
            Ok(file_paste::Paste::Screenshot(image)) => {
                save = Some(image);
                state.previous.clear();
                state.offset = 0;
            }
            Ok(_) => {
                state.notice = "请先复制一张图片（不是文件路径）".into();
                return;
            }
            Err(reason) => {
                state.notice = reason;
                return;
            }
        },
    }
    let offset = state.offset;
    state.choices.clear();
    state.next = None;
    state.notice = "正在加载…".into();
    state.loading = Some(IoTaskPool::get().spawn(async move {
        let mut notice = String::new();
        if let Some(image) = save {
            let bytes = STANDARD
                .decode(image.png_base64.as_bytes())
                .unwrap_or_else(|error| panic!("Invalid clipboard snapshot: {error}"));
            let name = format!("收藏-{}", image.id);
            let path = space
                .save_sticker(&name, bytes)
                .map_err(|e| e.to_string())?;
            tracing::info!(path, "已收藏剪贴板表情");
            notice = "已收藏到表情包".into();
        }
        let (paths, next) = space.sticker_page(offset).map_err(|e| e.to_string())?;
        let mut items = Vec::new();
        for path in paths {
            let name = path
                .file_name()
                .unwrap_or_else(|| panic!("Missing sticker name"))
                .to_string_lossy();
            match std::fs::read(&path)
                .and_then(|bytes| file_paste::images::snapshot(bytes, Uuid::new_v4(), &name))
            {
                Ok(image) => {
                    let data = STANDARD
                        .decode(image.png_base64.as_bytes())
                        .unwrap_or_else(|error| panic!("Invalid sticker snapshot: {error}"));
                    let preview = image::load_from_memory(&data)
                        .unwrap_or_else(|error| panic!("Invalid PNG snapshot: {error}"));
                    items.push((image, agentelier_ui_chat_images::render_image(preview)));
                }
                Err(error) => {
                    tracing::warn!(?path,%error,"表情无法读取");
                    notice = format!("无法读取：{name}");
                }
            }
        }
        if items.is_empty() && notice.is_empty() {
            notice = "还没有表情，复制图片后点收藏".into();
        }
        Ok(Page {
            items,
            next,
            notice,
        })
    }));
}
fn finish(
    mut picker: ResMut<Picker>,
    mut images: ResMut<Assets<Image>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if picker.loading.is_none() {
        return;
    }
    redraw.write(RequestRedraw);
    let Some(result) = check_ready(
        picker
            .bypass_change_detection()
            .loading
            .as_mut()
            .unwrap_or_else(|| panic!("Missing sticker load")),
    ) else {
        return;
    };
    picker.loading = None;
    match result {
        Ok(page) => {
            picker.next = page.next;
            picker.notice = page.notice;
            picker.choices = page
                .items
                .into_iter()
                .map(|(item, image)| (item, images.add(image)))
                .collect();
        }
        Err(reason) => {
            tracing::warn!(reason, "表情面板加载失败");
            picker.notice = reason;
        }
    }
}
fn display(
    picker: Res<Picker>,
    mut panels: Query<(Entity, Ref<Panel>, &mut Node)>,
    mut commands: Commands,
) {
    for (entity, panel, mut node) in &mut panels {
        if !picker.is_changed() && !panel.is_added() {
            continue;
        }
        commands.entity(entity).despawn_related::<Children>();
        node.display = if picker.open {
            Display::Flex
        } else {
            Display::None
        };
        if !picker.open {
            continue;
        }
        let prev = (!picker.previous.is_empty())
            .then(|| control("上一页", "previous", Action::Previous, false));
        let next = picker
            .next
            .map(|_| control("下一页", "next", Action::Next, false));
        let inline = picker.mode == Mode::Inline;
        let toolbar=commands.spawn_scene_with_error_handler(bsn!{
            Node{align_items:AlignItems::Center,flex_wrap:FlexWrap::Wrap,column_gap:px(4)} Children [
                @control("行内","inline",Action::Mode(Mode::Inline),inline)--
                @control("独立","block",Action::Mode(Mode::Block),!inline)--
                @control("＋ 收藏剪贴板图片","collect",Action::Collect,false)-- @prev-- @next-- @control("收起","close",Action::Toggle,false)
            ]
        }).id();
        let choices = picker
            .choices
            .iter()
            .map(|(image, handle)| choice(image.clone(), handle.clone()))
            .collect::<Vec<_>>();
        let notice = picker.notice.clone();
        let status = (!notice.is_empty())
            .then(|| bsn! {Text(notice) WidgetryText TextFont{font_size:FontSize::Px(15.0)}});
        let row=commands.spawn_scene_with_error_handler(bsn!{
            Node{align_items:AlignItems::Center,flex_wrap:FlexWrap::Wrap,column_gap:px(4)} Children [{choices}--@status]
        }).id();
        commands.entity(entity).add_children(&[toolbar, row]);
    }
}
fn choice(image: UserScreenshot, handle: Handle<Image>) -> Box<dyn Scene> {
    let name = image
        .filename
        .clone()
        .unwrap_or_else(|| panic!("Missing sticker filename"));
    let ratio = image.width as f32 / image.height as f32;
    let edge = 48.0;
    Box::new(
        bsn! {Name("ChatStickerChoice") @address_scene(format!("stickers/item/{name}"))
            template(move |_|Ok(AccessibleLabel::new(name.clone()))) template(move |_|Ok(Choice(image.clone())))
            @flat_button(JustifyContent::Center,bsn_list!{
                ImageNode{image:{handle.clone()}} Node{width:px(edge*ratio.min(1.0)),height:px(edge/ratio.max(1.0))} Pickable::IGNORE
            }) Node{width:px(60),height:px(60),padding:UiRect::all(px(4)),border_radius:BorderRadius::all(px(10))}
            on(|event:On<Activate>,mut commands:Commands|{let target=event.entity;commands.queue(move |world:&mut World|{insert(world,target);});})
        },
    )
}
pub(super) fn insert(world: &mut World, target: Entity) -> bool {
    if !world.resource::<Picker>().open {
        return false;
    }
    let Some(mut image) = world.get::<Choice>(target).map(|choice| choice.0.clone()) else {
        return false;
    };
    let Some(field) = composer_entity(world) else {
        return false;
    };
    if world.get::<bevy::ui::InteractionDisabled>(field).is_some()
        || WidgetryTextFieldHeadless::editor(world, field).is_ok_and(|e| e.is_composing())
    {
        return false;
    }
    let before = draft_history::capture(world, field);
    let mode = world.resource::<Picker>().mode;
    image.id = Uuid::new_v4();
    image.sticker = Some(match mode {
        Mode::Inline => {
            let range = before.anchor.min(before.caret)..before.anchor.max(before.caret);
            let byte = range.start;
            let mut text = before.draft.text.clone();
            text.replace_range(range.clone(), &STICKER_SPACE.to_string());
            let length = STICKER_SPACE.len_utf8();
            draft_history::set_text_and_caret(world, field, &text, byte + length);
            world
                .resource_mut::<DraftFiles>()
                .replace(range.clone(), length);
            world
                .resource_mut::<DraftAttachments>()
                .replace_inline(range, length);
            StickerPlacement::Inline { byte }
        }
        Mode::Block => {
            WidgetryTextFieldHeadless::focus_in_world(world, field)
                .unwrap_or_else(|error| panic!("Cannot focus composer: {error}"));
            StickerPlacement::Block
        }
    });
    tracing::info!(?mode,id=%image.id,"已向草稿插入表情");
    world
        .resource_mut::<DraftAttachments>()
        .items
        .push(DraftAttachment::Screenshot(image));
    world
        .resource_mut::<DraftHistory>()
        .record_confirmation(before);
    world.resource_mut::<ComposerCompletion>().reset();
    world.resource_mut::<Chat>().clear_draft_feedback();
    true
}

#[derive(Component)]
struct DraftIcon(Uuid);

#[derive(Component)]
struct DraftLayer;

// The editor must remain a leaf and its frame only accepts text field slots.
pub(super) fn draft_layer() -> impl Scene {
    bsn! {
        Name("ChatDraftStickerLayer") template(|_| Ok(DraftLayer)) Pickable::IGNORE
        Node {
            position_type: PositionType::Absolute, left: px(0), top: px(0),
            width: percent(100), height: percent(100), overflow: Overflow::clip(),
        }
    }
}

fn place(
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<(&EditableText, &ComputedNode, &UiGlobalTransform)>,
    layers: Query<(Entity, &ComputedNode, &UiGlobalTransform), With<DraftLayer>>,
    draft: Res<DraftAttachments>,
    mut icons: Query<(Entity, &DraftIcon, &mut Node)>,
    mut commands: Commands,
) {
    let Ok(field) = fields.single() else {
        return;
    };
    let Ok((editor, computed, transform)) = editors.get(field.editor) else {
        return;
    };
    if icons.is_empty() && !draft.items.iter().any(|item| item.inline().is_some()) {
        return;
    }
    let Some(layout) = editor.editor().try_layout() else {
        return;
    };
    let Ok((layer, container, outer)) = layers.single() else {
        return;
    };
    let offset =
        transform.translation - outer.translation + (container.size() - computed.size()) * 0.5;
    let composition = editor.editor().raw_compose();
    let mut existing = icons
        .iter_mut()
        .map(|(e, id, _)| (id.0, e))
        .collect::<std::collections::HashMap<_, _>>();
    for (image, byte) in draft.items.iter().filter_map(DraftAttachment::inline) {
        let byte = composition
            .as_ref()
            .filter(|range| byte >= range.start)
            .map_or(byte, |range| byte + range.len());
        let Some(cluster) = parley::Cluster::from_byte_index(layout, byte) else {
            continue;
        };
        let line = cluster.line();
        let metrics = line.metrics();
        let edge = cluster.advance();
        let origin = Vec2::new(
            cluster
                .visual_offset()
                .unwrap_or_else(|| panic!("Missing sticker position")),
            metrics.block_min_coord + (metrics.line_height - edge) * 0.5,
        );
        let scale = computed.inverse_scale_factor();
        let ratio = image.width as f32 / image.height as f32;
        let size = Vec2::new(ratio.min(1.0), 1.0 / ratio.max(1.0)) * edge;
        let pos =
            (offset + origin + (Vec2::splat(edge) - size) * 0.5 - editor.viewport.offset) * scale;
        let node = Node {
            position_type: PositionType::Absolute,
            left: px(pos.x),
            top: px(pos.y),
            width: px(size.x * scale),
            height: px(size.y * scale),
            ..default()
        };
        if let Some(entity) = existing.remove(&image.id) {
            icons
                .get_mut(entity)
                .unwrap_or_else(|error| panic!("Missing draft sticker: {error}"))
                .2
                .set_if_neq(node);
            continue;
        }
        let image = image.clone();
        let id = image.id;
        let child = commands.spawn_scene_with_error_handler(bsn! {
            Name("ChatDraftInlineSticker") Pickable::IGNORE
            template(move |_| Ok(DraftIcon(id)))
            template(move |_| Ok(agentelier_ui_chat_session::ScreenshotThumbnail(image.clone())))
            template(move |_| Ok(node.clone()))
        }).id();
        commands.entity(layer).add_child(child);
    }
    for entity in existing.into_values() {
        commands.entity(entity).despawn();
    }
}
