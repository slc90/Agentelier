use crate::{
    completion::ComposerCompletion, composer::Composer, draft_files::DraftFiles, file_paste,
};
use agentelier_ui_chat_session::{
    Chat, ChatDraft, DraftAttachment, DraftAttachments, DraftSnapshot, SavedDraft,
};
use bevy::{
    clipboard::Clipboard,
    ecs::system::SystemParam,
    input::keyboard::KeyboardInput,
    input_focus::FocusedInput,
    prelude::*,
    text::{EditableText, EditableTextSystems, FontCx, LayoutCx, TextEdit, TextReadWriteMode},
    ui::{InteractionDisabled, UiSystems},
};
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;
use std::{
    collections::VecDeque,
    mem,
    time::{Duration, Instant},
};

const MAX_UNDO_STEPS: usize = 100;
const TYPING_PAUSE: Duration = Duration::from_secs(1);

#[derive(Default, Resource)]
pub(super) struct DraftHistory {
    past: VecDeque<DraftSnapshot>,
    typing: Option<Typing>,
    composition: Option<DraftSnapshot>,
    pending_undos: VecDeque<usize>,
}

struct Typing {
    caret: usize,
    time: Instant,
}

#[derive(SystemParam)]
struct EditorContext<'w> {
    fonts: ResMut<'w, FontCx>,
    layout: ResMut<'w, LayoutCx>,
    clipboard: ResMut<'w, Clipboard>,
    attachments: ResMut<'w, DraftAttachments>,
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<DraftFiles>()
        .init_resource::<DraftHistory>()
        .add_systems(
            PostUpdate,
            apply_edits
                .after(UiSystems::Layout)
                .before(EditableTextSystems),
        );
}

impl DraftHistory {
    fn record(&mut self, before: DraftSnapshot, typing_caret: Option<usize>) {
        let now = Instant::now();
        let continues = typing_caret.is_some()
            && self.typing.as_ref().is_some_and(|typing| {
                typing.caret == before.caret && now.duration_since(typing.time) <= TYPING_PAUSE
            });
        self.typing = typing_caret.map(|caret| Typing { caret, time: now });
        if !continues {
            if self.past.len() == MAX_UNDO_STEPS {
                self.past.pop_front();
            }
            self.past.push_back(before);
        }
    }

    pub(super) fn record_confirmation(&mut self, before: DraftSnapshot) {
        self.record(before, None);
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub(super) fn request_undo(&mut self, editor: &EditableText) -> bool {
        if editor.is_composing()
            || (!self.can_undo() && !editor.pending_edits.iter().any(TextEdit::is_destructive))
        {
            return false;
        }
        // The observer runs between the surrounding focused inputs, whose text edits are queued.
        // Break at that position so later keystrokes stay after the undo even in the same frame.
        self.pending_undos.push_back(editor.pending_edits.len());
        true
    }

    fn finish_composition(&mut self, editor: &EditableText, files: &DraftFiles) {
        if let Some(before) = self.composition.take()
            && (editor.value() != before.draft.text.as_str() || files.0 != before.draft.files)
        {
            self.record(before, None);
        }
    }
}

pub(super) fn undo_shortcut(
    mut event: On<FocusedInput<KeyboardInput>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    fields: Query<&WidgetryTextFieldHeadless, (With<Composer>, Without<InteractionDisabled>)>,
    editors: Query<(&EditableText, &TextReadWriteMode), Without<InteractionDisabled>>,
    mut history: ResMut<DraftHistory>,
) {
    if event.input.key_code != KeyCode::KeyZ
        || !keyboard.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
        || keyboard.any_pressed([
            KeyCode::ShiftLeft,
            KeyCode::ShiftRight,
            KeyCode::AltLeft,
            KeyCode::AltRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ])
    {
        return;
    }
    let Ok(field) = fields.get(event.focused_entity) else {
        return;
    };
    if event.original_event_target() == field.editor
        && let Ok((editor, TextReadWriteMode::Editable)) = editors.get(field.editor)
    {
        event.propagate(false);
        if event.input.state.is_pressed() && !event.input.repeat {
            history.request_undo(editor);
        }
    }
}

fn apply_edits(
    fields: Query<&WidgetryTextFieldHeadless, (With<Composer>, Without<InteractionDisabled>)>,
    mut editors: Query<(&mut EditableText, &TextReadWriteMode), Without<InteractionDisabled>>,
    mut history: ResMut<DraftHistory>,
    mut files: ResMut<DraftFiles>,
    mut completion: ResMut<ComposerCompletion>,
    mut chat: ResMut<Chat>,
    mut context: EditorContext,
) {
    let Ok(field) = fields.single() else {
        return;
    };
    let Ok((mut editor, TextReadWriteMode::Editable)) = editors.get_mut(field.editor) else {
        return;
    };
    if editor.pending_edits.is_empty() && history.pending_undos.is_empty() {
        return;
    }

    let mut paste_failure = None;
    let mut undos = mem::take(&mut history.pending_undos);
    let mut edits = mem::take(&mut editor.pending_edits).into_iter();
    for position in 0..=edits.len() {
        while undos.front() == Some(&position) {
            undos.pop_front();
            history.typing = None;
            if !editor.is_composing()
                && let Some(before) = history.past.pop_back()
            {
                restore_snapshot(
                    &mut editor,
                    &mut files,
                    &mut context.attachments,
                    before,
                    &mut context.fonts,
                    &mut context.layout,
                );
                completion.reset();
                chat.clear_draft_feedback();
            }
        }
        if let Some(edit) = edits.next() {
            let paste = matches!(edit, TextEdit::Paste);
            match apply_edit(edit, &mut editor, &mut files, &mut history, &mut context) {
                Err(reason) => paste_failure = Some(reason),
                Ok(()) if paste => {
                    paste_failure = None;
                    chat.clear_draft_feedback();
                }
                Ok(()) => {}
            }
        }
    }
    if let Some(reason) = paste_failure {
        // Use the settled draft so other edits in this frame do not dismiss the feedback.
        chat.set_draft_feedback(editor.value().to_string(), format!("粘贴失败：{reason}"));
    }
}

fn apply_edit(
    edit: TextEdit,
    editor: &mut EditableText,
    files: &mut DraftFiles,
    history: &mut DraftHistory,
    context: &mut EditorContext,
) -> Result<(), String> {
    let starts_composition = !editor.is_composing()
        && matches!(&edit, TextEdit::ImeSetCompose { value, .. } if !value.is_empty());
    let typing = matches!(&edit, TextEdit::Insert(value) if !value.contains('\n'));
    let backward = matches!(edit, TextEdit::Backspace | TextEdit::BackspaceWord);
    let selection = *editor.editor().raw_selection();
    let before = (starts_composition || edit.is_destructive() || matches!(edit, TextEdit::Paste))
        .then(|| snapshot(editor, files, &context.attachments));
    let mut attached = false;
    let edit = match edit {
        TextEdit::Paste => match file_paste::resolve(context.attachments.files())? {
            file_paste::Paste::Text(edit) => edit,
            file_paste::Paste::Files { paths, files } => {
                attached = !files.is_empty();
                if attached {
                    context
                        .attachments
                        .items
                        .extend(files.into_iter().map(DraftAttachment::File));
                }
                if paths.is_empty() {
                    history.record(
                        before
                            .unwrap_or_else(|| panic!("File paste is missing its draft snapshot")),
                        None,
                    );
                    return Ok(());
                }
                TextEdit::Insert(paths.into())
            }
            file_paste::Paste::Screenshot(image) => {
                history.record(
                    before.unwrap_or_else(|| panic!("Paste is missing its draft snapshot")),
                    None,
                );
                context
                    .attachments
                    .items
                    .push(DraftAttachment::Screenshot(image));
                return Ok(());
            }
        },
        edit => edit,
    };
    editor.queue_edit(edit);
    editor.apply_pending_edits(
        &mut context.fonts,
        &mut context.layout.0,
        &mut context.clipboard,
        |_| true,
    );

    let after = editor.editor().raw_selection();
    if let Some(before) = before {
        let range = before.anchor.min(before.caret)..before.anchor.max(before.caret);
        let value = editor.value();
        let changed =
            value != before.draft.text.as_str() || (!range.is_empty() && after.is_collapsed());
        if changed
            && (!files.0.is_empty()
                || context
                    .attachments
                    .items
                    .iter()
                    .any(|item| item.inline().is_some()))
        {
            // Use the edit's actual selection to distinguish equal occurrences of a path.
            let new_len = value.into_iter().map(str::len).sum::<usize>();
            let old_len = before.draft.text.len();
            let removed = range.len().max(old_len.saturating_sub(new_len));
            let start = if backward && range.is_empty() {
                range.start - removed
            } else {
                range.start
            };
            context
                .attachments
                .replace_inline(start..start + removed, new_len + removed - old_len);
            files.replace(start..start + removed, new_len + removed - old_len);
        }
        if starts_composition {
            history.typing = None;
            history.composition = Some(before);
        } else if (changed || attached) && history.composition.is_none() {
            let typing_caret = (typing && range.is_empty()).then(|| after.focus().index());
            history.record(before, typing_caret);
        }
    } else if *after != selection {
        history.typing = None;
    }
    if !editor.is_composing() {
        history.finish_composition(editor, files);
    }
    Ok(())
}

fn snapshot(
    editor: &EditableText,
    files: &DraftFiles,
    attachments: &DraftAttachments,
) -> DraftSnapshot {
    let selection = editor.editor().raw_selection();
    let (anchor, caret) = if editor.is_composing() {
        let start = editor.value().into_iter().next().map_or(0, str::len);
        (start, start)
    } else {
        (selection.anchor().index(), selection.focus().index())
    };
    DraftSnapshot {
        draft: ChatDraft {
            text: editor.value().to_string(),
            files: files.0.clone(),
            attachments: attachments.clone(),
        },
        anchor,
        caret,
        viewport_offset: editor.viewport.offset,
    }
}

fn restore_snapshot(
    editor: &mut EditableText,
    files: &mut DraftFiles,
    attachments: &mut DraftAttachments,
    snapshot: DraftSnapshot,
    fonts: &mut FontCx,
    layout: &mut LayoutCx,
) {
    let mut driver = editor.editor_mut().driver(fonts, &mut layout.0);
    driver.clear_compose();
    driver.editor.set_text(&snapshot.draft.text);
    driver.select_byte_range(snapshot.anchor, snapshot.caret);
    editor.viewport.offset = snapshot.viewport_offset;
    files.0 = snapshot.draft.files;
    *attachments = snapshot.draft.attachments;
}

pub(super) fn capture(world: &World, field: Entity) -> DraftSnapshot {
    let editor = WidgetryTextFieldHeadless::editor(world, field)
        .unwrap_or_else(|reason| panic!("Cannot read chat draft: {reason}"));
    snapshot(
        editor,
        world.resource::<DraftFiles>(),
        world.resource::<DraftAttachments>(),
    )
}

pub(super) fn set_text_and_caret(world: &mut World, field: Entity, text: &str, caret: usize) {
    let entity = WidgetryTextFieldHeadless::editor_entity(world, field)
        .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
    WidgetryTextFieldHeadless::set_text_in_world(world, field, text)
        .unwrap_or_else(|error| panic!("Cannot update composer text: {error}"));
    world.resource_scope(|world, mut font: Mut<FontCx>| {
        world.resource_scope(|world, mut layout: Mut<LayoutCx>| {
            let mut editor = world
                .get_mut::<EditableText>(entity)
                .unwrap_or_else(|| panic!("Missing composer editor {entity}"));
            editor
                .editor_mut()
                .driver(&mut font, &mut layout.0)
                .move_to_byte(caret);
        });
    });
    WidgetryTextFieldHeadless::focus_in_world(world, field)
        .unwrap_or_else(|error| panic!("Cannot focus composer: {error}"));
}

pub(super) fn save(world: &mut World, field: Entity) -> SavedDraft {
    let current = capture(world, field);
    let mut history = world.resource_mut::<DraftHistory>();
    if let Some(before) = history.composition.take()
        && (current.draft.text != before.draft.text || current.draft.files != before.draft.files)
    {
        history.record(before, None);
    }
    SavedDraft {
        current,
        undo: mem::take(&mut history.past),
    }
}

pub(super) fn restore(world: &mut World, field: Entity, saved: SavedDraft) {
    world.resource_mut::<ComposerCompletion>().reset();
    *world.resource_mut::<DraftHistory>() = DraftHistory {
        past: saved.undo,
        ..default()
    };
    let DraftSnapshot {
        draft,
        anchor,
        caret,
        viewport_offset,
    } = saved.current;
    WidgetryTextFieldHeadless::set_text_in_world(world, field, draft.text)
        .unwrap_or_else(|reason| panic!("Cannot restore chat draft: {reason}"));
    let entity = WidgetryTextFieldHeadless::editor_entity(world, field)
        .unwrap_or_else(|reason| panic!("Missing restored draft editor: {reason}"));
    world.resource_scope(|world, mut fonts: Mut<FontCx>| {
        world.resource_scope(|world, mut layout: Mut<LayoutCx>| {
            let mut editor = world
                .get_mut::<EditableText>(entity)
                .unwrap_or_else(|| panic!("Missing restored chat draft editor {entity}"));
            editor
                .editor_mut()
                .driver(&mut fonts, &mut layout.0)
                .select_byte_range(anchor, caret);
            editor.viewport.offset = viewport_offset;
        });
    });
    world.resource_mut::<DraftFiles>().0 = draft.files;
    *world.resource_mut::<DraftAttachments>() = draft.attachments;
}
