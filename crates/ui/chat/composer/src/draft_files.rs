use crate::composer::Composer;
use agentelier_bridge_connection::FileReference;
use bevy::{
    clipboard::Clipboard,
    prelude::*,
    text::{EditableText, EditableTextSystems, FontCx, LayoutCx, TextEdit, TextReadWriteMode},
    ui::InteractionDisabled,
};
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;
use std::{mem, ops::Range};

#[derive(Default, Resource)]
pub(crate) struct DraftFiles(pub(crate) Vec<FileReference>);

pub(super) fn install(app: &mut App) {
    app.init_resource::<DraftFiles>().add_systems(
        PostUpdate,
        track_edits
            .after(bevy::ui::UiSystems::Layout)
            .after(crate::file_paste::resolve)
            .before(EditableTextSystems),
    );
}

impl DraftFiles {
    pub(super) fn replace(&mut self, range: Range<usize>, inserted: usize) {
        self.0.retain_mut(|reference| {
            if reference.range.end <= range.start {
                true
            } else if reference.range.start >= range.end {
                let removed = range.len();
                reference.range.start = reference.range.start - removed + inserted;
                reference.range.end = reference.range.end - removed + inserted;
                true
            } else {
                false
            }
        });
    }
}

fn track_edits(
    fields: Query<&WidgetryTextFieldHeadless, (With<Composer>, Without<InteractionDisabled>)>,
    mut editors: Query<
        (&mut EditableText, Option<&TextReadWriteMode>),
        Without<InteractionDisabled>,
    >,
    mut files: ResMut<DraftFiles>,
    mut font: ResMut<FontCx>,
    mut layout: ResMut<LayoutCx>,
    mut clipboard: ResMut<Clipboard>,
) {
    if files.0.is_empty() {
        return;
    }
    let Ok(field) = fields.single() else {
        return;
    };
    let Ok((mut editor, mode)) = editors.get_mut(field.editor) else {
        return;
    };
    if mode.is_some_and(|mode| *mode != TextReadWriteMode::Editable) {
        return;
    }
    if !editor.pending_edits.iter().any(TextEdit::is_destructive) {
        return;
    }

    // Absolute selection offsets distinguish edits made next to equal occurrences of a path.
    // Applying queued edits individually preserves those offsets when input is batched in one frame.
    for edit in mem::take(&mut editor.pending_edits) {
        let before = editor.value().to_string();
        let selection = committed_selection(&editor);
        let backward = matches!(edit, TextEdit::Backspace | TextEdit::BackspaceWord);
        let destructive = edit.is_destructive();
        editor.queue_edit(edit);
        editor.apply_pending_edits(&mut font, &mut layout.0, &mut clipboard, |_| true);
        let after = editor.value();
        let after_len = after.into_iter().map(str::len).sum::<usize>();
        if !destructive
            || (after == before.as_str()
                && (selection.is_empty() || !committed_selection(&editor).is_empty()))
        {
            continue;
        }
        let removed = selection.len().max(before.len().saturating_sub(after_len));
        let range = if backward && selection.is_empty() {
            selection.start - removed..selection.start
        } else {
            selection.start..selection.start + removed
        };
        files.replace(range, after_len + removed - before.len());
    }
}

fn committed_selection(editor: &EditableText) -> Range<usize> {
    if editor.is_composing() {
        let start = editor.value().into_iter().next().map_or(0, str::len);
        start..start
    } else {
        editor.editor().raw_selection().text_range()
    }
}
