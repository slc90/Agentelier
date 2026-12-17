use crate::{
    completion::ComposerCompletion,
    composer::composer_entity,
    draft_files::DraftFiles,
    draft_history::{self, DraftHistory},
};
use agentelier_bridge_connection::{DocumentId, UserScreenshot};
use agentelier_ui_chat_session::{
    Chat, DraftAttachments, DraftFile, DraftFileKind, FileSnapshot, address_scene, audio_preview,
    document_size, image_thumbnail,
};
use agentelier_ui_theme::{DIALOG, DIVIDER, Wash, surface};
use bevy::{prelude::*, text::LineBreak};
use bevy_widgetry::{text::WidgetryText, text_field::WidgetryTextFieldHeadless};

#[derive(Clone, Copy)]
pub(crate) enum AttachmentAction {
    Remove,
    Path,
}

fn display_name(name: &str) -> String {
    const PREFIX: usize = 14;
    const SUFFIX: usize = 11;
    let Some((end, _)) = name.char_indices().nth(PREFIX) else {
        return name.to_owned();
    };
    let Some((start, _)) = name.char_indices().rev().nth(SUFFIX - 1) else {
        return name.to_owned();
    };
    if start <= end {
        return name.to_owned();
    }
    format!("{}…{}", &name[..end], &name[start..])
}

const CARD_HEIGHT: f32 = 96.0;
const HEADER_HEIGHT: f32 = 44.0;
const CARD_BORDER: f32 = 1.0;
const CARD_PADDING_Y: f32 = 9.0;
const CONTENT_HEIGHT: f32 = CARD_HEIGHT - 2.0 * (CARD_BORDER + CARD_PADDING_Y);

fn frame(file: &DraftFile, address: String) -> impl Scene + use<> {
    let full = file.filename.clone();
    bsn! {
        template(move |_| Ok(AccessibleLabel::new(full.clone())))
        @address_scene(address)
        Node { height: px(CARD_HEIGHT), flex_shrink: 0.0,
            border: UiRect::all(px(CARD_BORDER)), padding: UiRect::axes(px(12), px(CARD_PADDING_Y)),
            border_radius: BorderRadius::all(px(12)) }
        BackgroundColor(DIALOG) BorderColor::all(DIVIDER) @surface(Wash::Glaze)
    }
}

pub(super) fn image_card(file: &DraftFile, image: &UserScreenshot) -> impl Scene + use<> {
    let address = format!("image/{}", file.id);
    let remove = super::remove_button(file.id, address.clone(), "移除图片");
    let path = super::path_button(file.id, address.clone());
    let thumbnail = image_thumbnail(image.clone(), CONTENT_HEIGHT);
    let frame = frame(file, address);
    bsn! {
        Name("ChatDraftImage")
        @frame
        Node { align_items: AlignItems::Center, column_gap: px(12) }
        Children [
            @thumbnail--
            Node { height: percent(100), flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd, justify_content: JustifyContent::SpaceBetween }
            Children [
                Node { height: px(HEADER_HEIGHT), flex_shrink: 0.0, align_items: AlignItems::Center }
                Children [ @remove ]--
                @path
            ]
        ]
    }
}

pub(super) fn card(document: &DraftFile) -> impl Scene + use<> {
    let id = document.id;
    let name = display_name(&document.filename);
    let address = format!("{}/{id}", document.kind.name());
    let remove = super::remove_button(id, address.clone(), "移除文件");
    let path = super::path_button(id, address.clone());
    let (kind, width) = match document.kind {
        DraftFileKind::Audio => ("ChatDraftAudio", px(420)),
        _ => ("ChatDraftDocument", px(300)),
    };
    let content: Box<dyn Scene> = match document.data.get() {
        Some(Ok(FileSnapshot::Audio(audio))) => {
            Box::new(audio_preview(audio.clone(), address.clone()))
        }
        status => {
            let status = match status {
                None => "读取中…".to_owned(),
                Some(Err(_)) => "读取失败".to_owned(),
                Some(Ok(_)) => format!("文件 · {}", document_size(document.bytes)),
            };
            Box::new(bsn! {
                Text(status) WidgetryText TextFont { font_size: FontSize::Px(14.0) } Pickable::IGNORE
            })
        }
    };
    let frame = frame(document, address);
    bsn! {
        Name(kind)
        @frame
        Node { width, flex_direction: FlexDirection::Column, justify_content: JustifyContent::SpaceBetween }
        Children [
            Node { width: percent(100), height: px(HEADER_HEIGHT), flex_shrink: 0.0,
                align_items: AlignItems::Center, column_gap: px(12) }
            Children [
                Text({name.clone()}) WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }
                TextFont { font_size: FontSize::Px(17.0) }
                Node { min_width: px(0), flex_grow: 1.0, max_height: px(HEADER_HEIGHT), overflow: Overflow::clip() }
                Pickable::IGNORE--
                @remove
            ]--
            Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, column_gap: px(14) }
            Children [
                Node { min_width: px(0), flex_grow: 1.0, flex_basis: px(0) }
                Children [@{content}]--
                @path
            ]
        ]
    }
}

pub(crate) fn edit_attachment(world: &mut World, id: DocumentId, action: AttachmentAction) -> bool {
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let Some(index) = world
        .resource::<DraftAttachments>()
        .items
        .iter()
        .position(|file| file.id() == id && file.inline().is_none())
    else {
        return false;
    };
    if WidgetryTextFieldHeadless::editor(world, field).is_ok_and(|editor| editor.is_composing()) {
        return false;
    }
    let before = draft_history::capture(world, field);
    if matches!(action, AttachmentAction::Path) {
        let range = before.anchor.min(before.caret)..before.anchor.max(before.caret);
        let mut text = before.draft.text.clone();
        let Some(file) = before.draft.attachments.items[index].file() else {
            return false;
        };
        let mut path = file.path.clone();
        if text[..range.start].ends_with(|c: char| !c.is_whitespace()) {
            path.insert(0, ' ');
        }
        if text[range.end..].starts_with(|c: char| !c.is_whitespace()) {
            path.push(' ');
        }
        text.replace_range(range.clone(), &path);
        draft_history::set_text_and_caret(world, field, &text, range.start + path.len());
        world
            .resource_mut::<DraftAttachments>()
            .replace_inline(range.clone(), path.len());
        world
            .resource_mut::<DraftFiles>()
            .replace(range, path.len());
        world.resource_mut::<ComposerCompletion>().reset();
    } else {
        super::focus_composer(world, field);
    }
    world
        .resource_mut::<DraftHistory>()
        .record_confirmation(before);
    world
        .resource_mut::<DraftAttachments>()
        .items
        .retain(|item| item.id() != id);
    world.resource_mut::<Chat>().clear_draft_feedback();
    true
}
