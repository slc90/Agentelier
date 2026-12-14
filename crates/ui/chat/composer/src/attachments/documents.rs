use super::DraftItem;
use crate::{
    completion::ComposerCompletion,
    composer::composer_entity,
    draft_files::DraftFiles,
    draft_history::{self, DraftHistory},
};
use agentelier_bridge_connection::DocumentId;
use agentelier_ui_chat_session::{
    Chat, DraftAttachments, DraftDocument, address_scene, document_size,
};
use agentelier_ui_theme::{DIALOG, DIVIDER, Wash, secondary_button, surface};
use bevy::{prelude::*, text::LineBreak, ui_widgets::Activate};
use bevy_widgetry::{text::WidgetryText, text_field::WidgetryTextFieldHeadless};

#[derive(Component)]
pub(super) struct Pending(DocumentId);

#[derive(Clone, Copy)]
pub(crate) enum DocumentAction {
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

pub(super) fn card(document: &DraftDocument) -> impl Scene + use<> {
    let id = document.id;
    let name = display_name(&document.filename);
    let full = document.filename.clone();
    let address = format!("document/{id}");
    let path = format!("{address}/path");
    let remove = format!("{address}/remove");
    bsn! {
        Name("ChatDraftDocument")
        template(move |_| Ok(AccessibleLabel::new(full.clone())))
        template(move |_| Ok(DraftItem(id)))
        @address_scene(address)
        Node { width: px(300), height: px(96), flex_shrink: 0.0,
            flex_direction: FlexDirection::Column, justify_content: JustifyContent::SpaceBetween,
            border: UiRect::all(px(1)), padding: UiRect::axes(px(12), px(9)),
            border_radius: BorderRadius::all(px(12)) }
        BackgroundColor(DIALOG) BorderColor::all(DIVIDER) @surface(Wash::Glaze)
        Children [
            Node { width: percent(100), height: px(44), flex_shrink: 0.0,
                align_items: AlignItems::Center, column_gap: px(12) }
            Children [
                Text({name.clone()}) WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }
                TextFont { font_size: FontSize::Px(17.0) }
                Node { width: px(238), max_height: px(44), overflow: Overflow::clip() }
                Pickable::IGNORE--
                Name("ChatRemoveDocument")
                template(|_| Ok(AccessibleLabel::new("移除文件")))
                @address_scene(remove)
                @super::remove_button()
                on(move |_: On<Activate>, mut commands: Commands| {
                    commands.queue(move |world: &mut World| { edit_document(world, id, DocumentAction::Remove); });
                })
            ]--
            Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Center, column_gap: px(14) }
            Children [
                Text("读取中…") WidgetryText TextFont { font_size: FontSize::Px(14.0) }
                template(move |_| Ok(Pending(id))) Pickable::IGNORE--
                Name("ChatDocumentPath")
                @address_scene(path)
                @super::editor_action()
                @secondary_button(bsn_list! {Text("仅路径") WidgetryText TextFont { font_size: FontSize::Px(15.0) }})
                Node { padding: UiRect::axes(px(9), px(3)), flex_shrink: 0.0 }
                on(move |_: On<Activate>, mut commands: Commands| {
                    commands.queue(move |world: &mut World| { edit_document(world, id, DocumentAction::Path); });
                })
            ]
        ]
    }
}

pub(super) fn refresh(
    draft: Res<DraftAttachments>,
    mut chat: ResMut<Chat>,
    mut labels: Query<(Entity, &Pending, &mut Text)>,
    mut commands: Commands,
) {
    for (entity, pending, mut label) in &mut labels {
        let Some(file) = draft.documents.iter().find(|file| file.id == pending.0) else {
            continue;
        };
        let Some(data) = file.data.get() else {
            continue;
        };
        if chat.showing_draft_feedback() && chat.feedback() == file.loading_notice() {
            chat.clear_draft_feedback();
        }
        label.0 = if data.is_ok() {
            format!("文件 · {}", document_size(file.bytes))
        } else {
            "读取失败".to_owned()
        };
        commands.entity(entity).remove::<Pending>();
    }
}

pub(crate) fn edit_document(world: &mut World, id: DocumentId, action: DocumentAction) -> bool {
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let Some(index) = world
        .resource::<DraftAttachments>()
        .documents
        .iter()
        .position(|file| file.id == id)
    else {
        return false;
    };
    if WidgetryTextFieldHeadless::editor(world, field).is_ok_and(|editor| editor.is_composing()) {
        return false;
    }
    let before = draft_history::capture(world, field);
    if matches!(action, DocumentAction::Path) {
        let range = before.anchor.min(before.caret)..before.anchor.max(before.caret);
        let mut text = before.draft.text.clone();
        let mut path = before.draft.attachments.documents[index].path.clone();
        if text[..range.start].ends_with(|c: char| !c.is_whitespace()) {
            path.insert(0, ' ');
        }
        if text[range.end..].starts_with(|c: char| !c.is_whitespace()) {
            path.push(' ');
        }
        text.replace_range(range.clone(), &path);
        draft_history::set_text_and_caret(world, field, &text, range.start + path.len());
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
        .documents
        .remove(index);
    world.resource_mut::<Chat>().clear_draft_feedback();
    true
}
