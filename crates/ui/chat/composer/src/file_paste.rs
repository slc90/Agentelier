use crate::composer::Composer;
use agentelier_ui_chat_session::Chat;
use bevy::{
    prelude::*,
    text::{EditableText, EditableTextSystems, TextEdit, TextReadWriteMode},
    ui::{InteractionDisabled, UiSystems},
};
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;
use clipboard_win::{Clipboard, formats::FileList, get, raw::is_format_avail};
use std::path::PathBuf;

#[derive(Message)]
pub(super) struct FilePasteFailed(String);

pub(super) fn install(app: &mut App) {
    app.add_message::<FilePasteFailed>().add_systems(
        PostUpdate,
        (
            resolve.after(UiSystems::Layout).before(EditableTextSystems),
            report_failure.after(EditableTextSystems),
        ),
    );
}

pub(super) fn resolve(
    fields: Query<&WidgetryTextFieldHeadless, (With<Composer>, Without<InteractionDisabled>)>,
    mut editors: Query<
        (&mut EditableText, Option<&TextReadWriteMode>),
        Without<InteractionDisabled>,
    >,
    mut failures: MessageWriter<FilePasteFailed>,
) {
    let Ok(field) = fields.single() else {
        return;
    };
    let Ok((mut editor, mode)) = editors.get_mut(field.editor) else {
        return;
    };
    if mode.is_some_and(|mode| *mode != TextReadWriteMode::Editable)
        || !editor
            .pending_edits
            .iter()
            .any(|edit| matches!(edit, TextEdit::Paste))
    {
        return;
    }
    editor.pending_edits.retain_mut(|edit| {
        if !matches!(edit, TextEdit::Paste) {
            return true;
        }
        match read_clipboard() {
            Ok(Some(paths)) => {
                *edit = TextEdit::Insert(paths.into());
                true
            }
            Ok(None) => true,
            Err(reason) => {
                failures.write(FilePasteFailed(reason));
                false
            }
        }
    });
}

fn report_failure(
    mut failures: MessageReader<FilePasteFailed>,
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText>,
    mut chat: ResMut<Chat>,
) {
    let Some(FilePasteFailed(reason)) = failures.read().last() else {
        return;
    };
    let field = fields
        .single()
        .unwrap_or_else(|error| panic!("Missing composer for clipboard feedback: {error}"));
    let editor = editors
        .get(field.editor)
        .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
    // Snapshot the draft after other queued edits so they cannot dismiss this failure.
    chat.set_draft_feedback(
        editor.value().to_string(),
        format!("粘贴文件失败：{reason}"),
    );
}

fn read_clipboard() -> Result<Option<String>, String> {
    let clipboard = Clipboard::new().map_err(|error| format!("无法打开剪贴板（{error}）"))?;
    if !is_format_avail((&FileList).into()) {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = get(FileList).map_err(|error| {
        // A clipboard owner can leave delayed data unavailable without setting a Win32 error.
        if error.raw_code() == 0 {
            "剪贴板未提供文件列表。".to_owned()
        } else {
            format!("无法读取剪贴板文件列表（{error}）")
        }
    })?;
    drop(clipboard);
    if paths.is_empty() {
        return Err("剪贴板文件列表为空或无法读取。".to_owned());
    }
    let paths = paths
        .into_iter()
        .enumerate()
        .map(|(index, path)| {
            let number = index + 1;
            if !path.is_absolute() {
                return Err(format!("剪贴板中的第 {number} 条路径不是绝对路径。"));
            }
            path.into_os_string()
                .into_string()
                .map_err(|_| format!("剪贴板中的第 {number} 条路径无法转换为文本。"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(paths.join(" ")))
}
