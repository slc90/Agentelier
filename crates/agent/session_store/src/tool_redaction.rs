use aho_corasick::{
    Anchored, Input,
    automaton::{Automaton, StateID},
    nfa::contiguous::NFA,
};
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};

fn credential_name(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "API_KEY",
        "APIKEY",
        "OPENAI_KEY",
        "ACCESS_KEY",
        "ACCESS_KEY_ID",
        "PRIVATE_KEY",
        "SIGNING_KEY",
        "SECRET",
        "SECRET_KEY",
        "TOKEN",
        "PASSWORD",
        "PASSWD",
        "PASSPHRASE",
        "AUTHORIZATION",
        "CONNECTION_STRING",
        "DATABASE_URL",
        "NPM_AUTH",
        "DOCKER_AUTH_CONFIG",
    ];
    let name = name.to_ascii_uppercase();
    NAMES.iter().any(|suffix| {
        name.strip_suffix(suffix)
            .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('_'))
    })
}

struct Credentials {
    matcher: NFA,
    start: StateID,
    prefixes: HashMap<StateID, usize>,
}

static CREDENTIALS: LazyLock<Option<Credentials>> = LazyLock::new(|| {
    let mut patterns = Vec::new();
    for (name, value) in std::env::vars_os() {
        if !name.to_str().is_some_and(credential_name) {
            continue;
        }
        let Ok(value) = value.into_string() else {
            continue;
        };
        if value.trim().is_empty() {
            continue;
        }
        // A shell can print JSON inside another tool's text field.
        let escaped = Value::String(value.clone()).to_string();
        patterns.push(escaped[1..escaped.len() - 1].to_owned());
        patterns.push(value);
    }
    if patterns.is_empty() {
        return None;
    }
    patterns.sort_unstable();
    patterns.dedup();
    let matcher =
        NFA::new(&patterns).unwrap_or_else(|_| panic!("Cannot build tool credential matcher"));
    let start = matcher
        .start_state(Anchored::No)
        .unwrap_or_else(|_| panic!("Expected unanchored credential matcher"));
    // Retain only an undecided suffix across reads, not the last N bytes of every prompt.
    let mut prefixes = HashMap::new();
    for pattern in &patterns {
        let mut state = start;
        for (i, byte) in pattern.bytes().take(pattern.len() - 1).enumerate() {
            state = matcher.next_state(Anchored::No, state, byte);
            prefixes.insert(state, i + 1);
        }
    }
    Some(Credentials {
        matcher,
        start,
        prefixes,
    })
});

fn matches<'a>(matcher: &'a NFA, text: &'a str) -> impl Iterator<Item = aho_corasick::Match> + 'a {
    matcher
        .try_find_overlapping_iter(Input::new(text.as_bytes()))
        .unwrap_or_else(|_| panic!("Expected overlapping credential matches"))
}

fn is_credential(matcher: &NFA, text: &str) -> bool {
    text.len() <= matcher.max_pattern_len()
        && text.len() >= matcher.min_pattern_len()
        && matches(matcher, text).any(|found| found.len() == text.len())
}

fn masked(matcher: &NFA, text: &str) -> Option<String> {
    let mut masked = None;
    for found in matches(matcher, text) {
        let bytes = masked.get_or_insert_with(|| text.as_bytes().to_vec());
        bytes[found.range()].fill(b'*');
    }
    masked.map(|bytes| {
        String::from_utf8(bytes).unwrap_or_else(|_| panic!("Credential replacement split UTF-8"))
    })
}

fn mask_value(matcher: &NFA, field: &str, value: &mut Value) -> bool {
    match value {
        Value::String(text) => {
            // These receipts are parsed again to restore tool access, memory and process identity.
            if (matches!(
                field,
                "id" | "revision" | "session_id" | "task_id" | "process_id"
            ) && uuid::Uuid::try_parse(text).is_ok()
                && !is_credential(matcher, text))
                || (field == "view"
                    && matches!(text.as_str(), "active" | "management" | "confirmation"))
                || (field == "groups"
                    && matches!(
                        text.as_str(),
                        "mcp"
                            | "mcp_resources"
                            | "skills"
                            | "sliders"
                            | "widgets"
                            | "images"
                            | "media"
                            | "memory"
                            | "tasks"
                            | "agents"
                    ))
            {
                return false;
            }
            if let Some(clean) = masked(matcher, text) {
                *text = clean;
                return true;
            }
            false
        }
        Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= mask_value(matcher, field, item);
            }
            changed
        }
        Value::Object(fields) => {
            let mut changed = false;
            for (key, item) in fields {
                changed |= mask_value(matcher, key, item);
            }
            changed
        }
        Value::Number(number) if credential_name(field) => {
            let text = number.to_string();
            if !is_credential(matcher, &text) {
                return false;
            }
            *value = Value::String("*".repeat(text.len()));
            true
        }
        _ => false,
    }
}

pub fn redacted(text: &str) -> Option<String> {
    let matcher = &CREDENTIALS.as_ref()?.matcher;
    if text.trim_start().starts_with(['{', '[', '"']) {
        // Structured credentials such as DOCKER_AUTH_CONFIG can be a complete JSON document.
        if is_credential(matcher, text.trim()) {
            return masked(matcher, text);
        }
        if let Ok(mut value) = serde_json::from_str::<Value>(text) {
            return mask_value(matcher, "", &mut value).then(|| value.to_string());
        }
    }
    masked(matcher, text)
}

pub fn redact(text: &mut String) {
    if let Some(clean) = redacted(text) {
        *text = clean;
    }
}

#[derive(Default)]
pub struct Stream {
    state: Option<StateID>,
    pending: Vec<u8>,
}

impl Stream {
    pub fn push(&mut self, chunk: &[u8], mut emit: impl FnMut(&[u8])) {
        let Some(credentials) = CREDENTIALS.as_ref() else {
            emit(chunk);
            return;
        };
        let matcher = &credentials.matcher;
        let mut state = self.state.unwrap_or(credentials.start);
        for &byte in chunk {
            self.pending.push(byte);
            state = matcher.next_state(Anchored::No, state, byte);
            if matcher.is_match(state) {
                for index in 0..matcher.match_len(state) {
                    let length = matcher.pattern_len(matcher.match_pattern(state, index));
                    // Earlier bytes of an overlapping match may already have been masked and emitted.
                    let start = self.pending.len().saturating_sub(length);
                    self.pending[start..].fill(b'*');
                }
            }
        }
        self.state = Some(state);
        let keep = credentials
            .prefixes
            .get(&state)
            .copied()
            .unwrap_or_default();
        let ready = self.pending.len().saturating_sub(keep);
        if ready != 0 {
            emit(&self.pending[..ready]);
            self.pending.drain(..ready);
        }
    }

    pub fn finish(self) -> Vec<u8> {
        self.pending
    }
}
