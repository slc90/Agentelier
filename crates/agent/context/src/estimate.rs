use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::io::Cursor;

pub(crate) const BYTES_PER_TOKEN: u64 = 4;
const RESIZED_IMAGE_BYTES: u64 = 7_373;
const SCREEN_TOKEN_BUDGET: u64 = 16 * 1024;
pub(super) const SCREEN_WINDOW: usize =
    (SCREEN_TOKEN_BUDGET / RESIZED_IMAGE_BYTES.div_ceil(BYTES_PER_TOKEN)) as usize;
const ORIGINAL_IMAGE_PATCH_SIZE: u32 = 32;
const ORIGINAL_IMAGE_MAX_PATCHES: u64 = 10_000;
const REASONING_WRAPPER_BYTES: u64 = 650;

pub(crate) fn text_tokens(text: &str) -> u64 {
    (text.len() as u64).div_ceil(BYTES_PER_TOKEN)
}

fn audio_tokens(bytes: u64) -> u64 {
    const WAV_BASE64_BYTES_PER_SECOND: u64 =
        agentelier_agent_models::file_input::AUDIO_RATE as u64 * 2 * 4 / 3;
    const AUDIO_TOKENS_PER_SECOND: u64 = 16;
    bytes.div_ceil(WAV_BASE64_BYTES_PER_SECOND) * AUDIO_TOKENS_PER_SECOND
}

fn document_bytes(data_url: &str) -> u64 {
    let (mime, _) = data_url
        .strip_prefix("data:")
        .and_then(|data| data.split_once(';'))
        .unwrap_or_else(|| panic!("Missing document media type"));
    // The server extracts pages, Office text or spreadsheet samples. Counting
    // the entire container as text would reject even a single large illustration.
    if mime.starts_with("application/vnd.")
        || matches!(
            mime,
            "application/pdf"
                | "application/msword"
                | "application/rtf"
                | "text/csv"
                | "text/tsv"
                | "text/x-iif"
                | "message/rfc822"
        )
    {
        const EXTRACTED_FILE_TOKENS: u64 = 4_096;
        EXTRACTED_FILE_TOKENS * BYTES_PER_TOKEN
    } else {
        agentelier_agent_models::file_input::decoded_bytes(data_url) as u64
    }
}

pub(super) fn user_tokens(user: &agentelier_agent_session_store::UserMessage) -> u64 {
    let documents: u64 = user
        .documents
        .iter()
        .map(|file| document_bytes(&file.data_url))
        .sum();
    (user.text.len() as u64 + user.screenshots.len() as u64 * RESIZED_IMAGE_BYTES + documents)
        .div_ceil(BYTES_PER_TOKEN)
        + user
            .audios
            .iter()
            .map(|audio| audio_tokens(audio.audio_url.len() as u64))
            .sum::<u64>()
        + user
            .microphone_wav
            .as_ref()
            .map_or(0, |wav| audio_tokens(wav.len() as u64))
}

pub(super) fn tool_tokens(tools: &[Value]) -> u64 {
    if tools.is_empty() {
        return 0;
    }
    json_bytes(&tools).div_ceil(BYTES_PER_TOKEN)
}

pub(super) fn item_tokens(item: &Value) -> u64 {
    let kind = item["type"]
        .as_str()
        .or_else(|| item["role"].as_str().map(|_| "message"));
    let encrypted = || text_bytes(&item["encrypted_content"]);
    let bytes = match kind {
        Some("message") => content_bytes(&item["content"]),
        Some("reasoning") => (encrypted() * 3 / 4).saturating_sub(REASONING_WRAPPER_BYTES),
        Some("compaction" | "compaction_summary" | "context_compaction") => encrypted().div_ceil(3),
        Some("function_call" | "custom_tool_call") => {
            let namespace = item["namespace"].as_str().unwrap_or("functions");
            text_bytes(&item["name"])
                + namespace.len() as u64
                + text_bytes(&item["arguments"])
                + text_bytes(&item["input"])
        }
        Some("function_call_output" | "custom_tool_call_output") => {
            content_bytes(&item["output"])
                + text_bytes(&item["call_id"])
                + text_bytes(&item["name"])
                + text_bytes(&item["namespace"])
        }
        Some("additional_tools" | "tool_search_output") => json_bytes(&item["tools"]),
        Some("tool_search_call") => json_bytes(&item["arguments"]),
        Some("local_shell_call" | "web_search_call") if !item["action"].is_null() => {
            json_bytes(&item["action"])
        }
        Some("image_generation_call") => {
            let result = if text_bytes(&item["result"]) == 0 {
                0
            } else {
                RESIZED_IMAGE_BYTES
            };
            text_bytes(&item["revised_prompt"]) + result
        }
        _ => 0,
    };
    bytes.div_ceil(BYTES_PER_TOKEN)
}

fn content_bytes(content: &Value) -> u64 {
    let Some(parts) = content.as_array() else {
        return text_bytes(content);
    };
    parts
        .iter()
        .map(|part| match part["type"].as_str() {
            Some("input_text" | "output_text") => text_bytes(&part["text"]),
            Some("refusal") => text_bytes(&part["refusal"]),
            Some("input_image") => image_bytes(part),
            Some("input_file") => part["file_data"].as_str().map_or(0, document_bytes),
            Some("input_audio") => audio_tokens(text_bytes(&part["audio_url"])) * BYTES_PER_TOKEN,
            Some("encrypted_content") => (text_bytes(&part["encrypted_content"]) * 9).div_ceil(16),
            _ => 0,
        })
        .sum()
}

fn text_bytes(value: &Value) -> u64 {
    value.as_str().map_or(0, |text| text.len() as u64)
}

fn json_bytes(value: &impl serde::Serialize) -> u64 {
    serde_json::to_vec(value)
        .unwrap_or_else(|error| panic!("Could not measure serialized request content: {error}"))
        .len() as u64
}

fn image_bytes(part: &Value) -> u64 {
    if part["detail"] != "original" {
        return RESIZED_IMAGE_BYTES;
    }
    if part["file_id"].is_string() {
        return ORIGINAL_IMAGE_MAX_PATCHES * BYTES_PER_TOKEN;
    }
    part["image_url"]
        .as_str()
        .and_then(inline_image_patches)
        .map_or(RESIZED_IMAGE_BYTES, |patches| patches * BYTES_PER_TOKEN)
}

fn inline_image_patches(url: &str) -> Option<u64> {
    let (metadata, payload) = url.split_once(',')?;
    let mut parameters = metadata.split(';');
    let media_type = parameters.next()?.get(.."data:image/".len())?;
    if !media_type.eq_ignore_ascii_case("data:image/")
        || !parameters.any(|part| part.eq_ignore_ascii_case("base64"))
    {
        return None;
    }
    let bytes = STANDARD.decode(payload).ok()?;
    let dimensions = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    let patches = |length: u32| u64::from(length.div_ceil(ORIGINAL_IMAGE_PATCH_SIZE));
    Some((patches(dimensions.0) * patches(dimensions.1)).min(ORIGINAL_IMAGE_MAX_PATCHES))
}
