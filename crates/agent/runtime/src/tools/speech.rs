use super::{ToolDefinition, ToolResult};
use crate::voice::{Segment, Utterance, Voice, VoiceEmotion as Emotion, VoiceModel};
use agentelier_agent_context::{SPEAK_TOOL, repeats_speech};
use agentelier_agent_session_store::{
    HistoryMessage, ResponseResult, TaskExecution, TaskResources,
};
use agentelier_agent_turns::{SpeechOpening, ToolInvocation, TurnDestination};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Instant};
use tokio_util::sync::CancellationToken;

pub(super) const GUIDANCE: &str = concat!("\n\n", include_str!("speech.md"));

pub fn speech_receipts(
    session: &agentelier_agent_session_store::Session,
) -> std::collections::HashMap<&str, String> {
    session
        .tool_outputs()
        .iter()
        .filter(|output| session.tool_tasks()[&output.origin.task].name == SPEAK_TOOL)
        .map(|output| {
            if output.result.execution != TaskExecution::Succeeded {
                return (output.origin.call_id.as_str(), String::new());
            }
            let receipt: Value = serde_json::from_str(&output.result.text)
                .unwrap_or_else(|reason| panic!("Invalid speech receipt: {reason}"));
            (
                output.origin.call_id.as_str(),
                receipt["played"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

const MAX_CHARACTERS: usize = 96;
const MAX_OPENING: usize = 24;
use super::MAX_SPEECH_PARTS as MAX_PARTS;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Speech {
    opening: Option<String>,
    parts: Vec<Part>,
    screen_rect: Option<[i32; 4]>,
    #[serde(default)]
    voice_only: bool,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Part {
    text: String,
    reading: Option<String>,
    #[serde(default)]
    emotion: Emotion,
    intensity: Option<f32>,
    #[serde(default)]
    pace: Pace,
    #[serde(default)]
    emphasis: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum Pace {
    Slow,
    #[default]
    Normal,
    Quick,
}

fn valid_opening(text: &str) -> bool {
    text.chars().count() <= MAX_OPENING
        && text.chars().any(char::is_alphanumeric)
        && !text.chars().any(invalid_character)
}

fn invalid_character(c: char) -> bool {
    c.is_control() || ('\u{e000}'..='\u{f8ff}').contains(&c)
}

fn valid_wording<'a>(parts: impl Iterator<Item = &'a str>, mut characters: usize) -> bool {
    let mut has_words = false;
    for text in parts {
        if text.trim().is_empty() || text.chars().any(invalid_character) {
            return false;
        }
        characters += text.chars().count();
        has_words |= text.chars().any(char::is_alphanumeric);
    }
    has_words && characters <= MAX_CHARACTERS
}

pub(super) fn start_opening(
    voice: &Arc<Voice>,
    arguments: &str,
    call_id: &str,
    destination: &TurnDestination,
    cancel: &CancellationToken,
) -> Option<SpeechOpening> {
    // The model may put the turn-ending flag before the opening. Never start on an
    // incomplete string, a nested field, or a prefix containing screen coordinates.
    let mut field = arguments.trim_start().strip_prefix('{')?.trim_start();
    if let Some(rest) = field.strip_prefix("\"voice_only\"") {
        let flag = rest.trim_start().strip_prefix(':')?.trim_start();
        field = flag
            .strip_prefix("true")
            .or_else(|| flag.strip_prefix("false"))?
            .trim_start()
            .strip_prefix(',')?
            .trim_start();
    }
    let value = field
        .strip_prefix("\"opening\"")?
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let mut stream = serde_json::Deserializer::from_str(value).into_iter::<String>();
    let text = stream.next()?.ok()?;
    if !value[stream.byte_offset()..].trim_start().starts_with(',') || !valid_opening(&text) {
        return None;
    }
    let (spoken, utterance) = Speech::request(
        voice.model(),
        &[Part {
            text: text.clone(),
            ..Default::default()
        }],
    );
    let target = destination.clone();
    let session = destination.snapshot().id;
    let id = call_id.to_owned();
    let started = Instant::now();
    let mut first = true;
    let report = Box::new(move |characters| {
        if first {
            first = false;
            tracing::debug!(%session, first_audio_ms = started.elapsed().as_millis(), "设备已开始播放开场句");
        }
        target.speech_progress(session, &id, spoken.chars().take(characters).collect());
    });
    let active = voice.reserve(cancel);
    let token = active.clone();
    let cancel = cancel.clone();
    let voice = Arc::clone(voice);
    let prefix = text.clone();
    let playback = tokio::spawn(async move {
        let progress = voice
            .speak(session, utterance, report, cancel, token.clone())
            .await?;
        if progress.interrupted {
            token.cancel();
        }
        Ok(prefix.chars().take(progress.characters).collect())
    });
    Some(SpeechOpening {
        call_id: call_id.to_owned(),
        text,
        active,
        playback,
    })
}

impl Speech {
    fn parse(arguments: &str) -> Result<Self, String> {
        let speech: Self = serde_json::from_str(arguments).map_err(|_| {
            // Serde errors can quote unplayed speech, which must stay out of the receipt.
            "请按 speak 的参数定义填写完整对象。parts 至少包含一个带 text 的语段，历史中的空对象不能用于发言。若仍无法发言，请用文字答复。".to_owned()
        })?;
        if speech
            .opening
            .as_deref()
            .is_some_and(|opening| !valid_opening(opening) || speech.screen_rect.is_some())
        {
            return Err(format!(
                "开场句限 {MAX_OPENING} 字，指示屏幕时请只使用 parts。"
            ));
        }
        let opening = speech
            .opening
            .as_deref()
            .map_or(0, |text| text.chars().count());
        if !(1..=MAX_PARTS).contains(&speech.parts.len())
            || !valid_wording(speech.parts.iter().map(|p| p.text.as_str()), opening)
            || !valid_wording(speech.parts.iter().map(Part::spoken), opening)
            || speech.parts.iter().any(|part| {
                part.intensity
                    .is_some_and(|level| !(0.0..=1.0).contains(&level))
            })
        {
            return Err(format!(
                "请提供 1 至 {MAX_PARTS} 个非空语段。原文和朗读内容各限 {MAX_CHARACTERS} 字，读法相同时将 reading 设为 null。强度范围为 0 到 1。"
            ));
        }
        Ok(speech)
    }

    fn join_opening(&mut self) {
        if let Some(text) = self.opening.take() {
            self.parts.insert(
                0,
                Part {
                    text,
                    ..Default::default()
                },
            );
        }
    }

    fn request(model: VoiceModel, parts: &[Part]) -> (String, Utterance) {
        let mut text = String::new();
        let mut original_offsets = vec![0];
        let mut segments = Vec::with_capacity(parts.len());
        let mut end = 0;
        for part in parts {
            text.push_str(&part.text);
            let width = part.text.chars().count();
            if model == VoiceModel::Breeze && part.spoken() != part.text {
                part.breeze_offsets(end, &mut original_offsets);
            } else {
                let length = part.spoken().chars().count();
                original_offsets.extend((1..=length).map(|i| end + width * i / length));
            }
            end += width;
            const NORMAL_INTENSITY: f32 = 0.7;
            let intensity = part.intensity.unwrap_or(NORMAL_INTENSITY);
            segments.push(Segment {
                end,
                emotion: part.emotion,
                intensity,
                emphasis: part.emphasis,
            });
        }
        let body = match model {
            VoiceModel::ZonoMini => Self::zonos(parts, &segments),
            VoiceModel::Breeze => Self::breeze(parts, &segments),
        };
        (
            text,
            Utterance {
                body,
                segments,
                original_offsets,
            },
        )
    }

    fn breeze(parts: &[Part], segments: &[Segment]) -> Value {
        let mut runs = Vec::new();
        let mut instruction = String::new();
        let mut text = String::new();
        for (part, segment) in parts.iter().zip(segments) {
            let next = part.instruction(segment.intensity);
            // A punctuation-only part cannot seed a separate generation.
            if !part.spoken().chars().any(char::is_alphanumeric) {
                text.push_str(part.spoken());
                continue;
            }
            if next != instruction && text.chars().any(char::is_alphanumeric) {
                runs.push(json!({"text":text, "instruction":instruction}));
                text.clear();
            }
            instruction = next;
            text.push_str(part.spoken());
        }
        runs.push(json!({"text":text, "instruction":instruction}));
        json!({"runs":runs})
    }

    fn zonos(parts: &[Part], segments: &[Segment]) -> Value {
        // Longer silence prefill can suppress an initial Mandarin interjection with this voice.
        const SILENCE_PREFILL_FRAMES: u8 = 1;
        const TEMPERATURE: f64 = 0.75;
        const SEED: u32 = 41;
        let mut spoken = String::new();
        let mut spans = Vec::new();
        let mut controls = BTreeMap::from([("delivery.tempo", NORMAL_TEMPO)]);
        let mut spoken_end = 0;
        for (part, segment) in parts.iter().zip(segments) {
            let spoken_start = spoken_end;
            spoken.push_str(part.spoken());
            spoken_end += part.spoken().chars().count();
            let adjustments = part.adjustments(segment.intensity);
            if parts.len() == 1 && !part.emphasis {
                for (key, dose) in adjustments {
                    *controls.entry(key).or_default() += dose;
                }
            } else if !adjustments.is_empty() {
                spans.push(
                    json!({"start": spoken_start, "end": spoken_end, "controls": adjustments}),
                );
            }
        }
        let mut body = json!({
            "text": spoken, "temperature": TEMPERATURE, "seed": SEED,
            "controls": controls,
            "silence_prefill_frames": SILENCE_PREFILL_FRAMES,
        });
        if !spans.is_empty() {
            body["control_spans"] = spans.into();
            body["control_span_follow"] = "reading".into();
        }
        body
    }
}

const NORMAL_TEMPO: f64 = -0.2;

impl Part {
    fn spoken(&self) -> &str {
        self.reading.as_deref().unwrap_or(&self.text)
    }

    fn breeze_offsets(&self, start: usize, offsets: &mut Vec<usize>) {
        // A common edge may land inside a version number or an English word.
        // Keep such a word together even if the pronunciation changes only one letter.
        fn splits_word(text: &[char], at: usize) -> bool {
            let (left, right) = text.split_at(at);
            let non_joiner = |&&c: &&char| !matches!(c, '.' | ',' | '-' | '_' | '\'' | '/' | ':');
            left.iter()
                .rev()
                .find(non_joiner)
                .is_some_and(char::is_ascii_alphanumeric)
                && right
                    .iter()
                    .find(non_joiner)
                    .is_some_and(char::is_ascii_alphanumeric)
        }

        let original: Vec<_> = self.text.chars().collect();
        let spoken: Vec<_> = self.spoken().chars().collect();
        let mut prefix = original
            .iter()
            .zip(&spoken)
            .take_while(|(a, b)| a == b)
            .count();
        let mut suffix = original[prefix..]
            .iter()
            .rev()
            .zip(spoken[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        while splits_word(&original, prefix) || splits_word(&spoken, prefix) {
            prefix -= 1;
        }
        while splits_word(&original, original.len() - suffix)
            || splits_word(&spoken, spoken.len() - suffix)
        {
            suffix -= 1;
        }
        // An interrupted reading cannot establish which original characters
        // correspond to the middle of a rewritten phrase.
        offsets.extend((1..=spoken.len()).map(|i| {
            let remaining = spoken.len() - i;
            if remaining == 0 || (i > prefix && remaining <= suffix) {
                start + original.len() - remaining
            } else {
                start + i.min(prefix)
            }
        }));
    }

    fn instruction(&self, intensity: f32) -> String {
        const SUBTLE: f32 = 0.4;
        const STRONG: f32 = 0.8;
        let mood = match self.emotion {
            Emotion::Natural => "",
            Emotion::Calm => "平静温和",
            Emotion::Happy => "轻快喜悦",
            Emotion::Excited => "兴奋激动",
            Emotion::Surprised => "惊讶",
            Emotion::Confused => "疑惑",
            Emotion::Sad => "伤心委屈",
            Emotion::Annoyed => "生气不满",
            Emotion::Disgusted => "厌恶",
            Emotion::Impatient => "不耐烦",
        };
        let mut direction = String::new();
        if !mood.is_empty() && intensity > 0.0 {
            direction.push_str(if intensity < SUBTLE {
                "语气略显"
            } else if intensity >= STRONG {
                "语气十分"
            } else {
                "语气"
            });
            direction.push_str(mood);
            direction.push('。');
        }
        direction.push_str(match self.pace {
            Pace::Normal => "",
            Pace::Quick => "语速稍快。",
            Pace::Slow => "稍微放慢语速。",
        });
        if self.emphasis {
            direction.push_str("加重语气。");
        }
        direction
    }

    fn adjustments(&self, intensity: f32) -> BTreeMap<&'static str, f64> {
        const EMPHASIS: f64 = 4.0;
        let mut controls = BTreeMap::new();
        let tempo = match self.pace {
            Pace::Slow => -0.8,
            Pace::Normal => NORMAL_TEMPO,
            Pace::Quick => 0.7,
        };
        if !matches!(self.pace, Pace::Normal) {
            // Span controls add to the request-wide steering vector.
            controls.insert("delivery.tempo", tempo - NORMAL_TEMPO);
        }
        let mood = match self.emotion {
            Emotion::Natural => None,
            Emotion::Calm => Some(("emotions.serene", 4.0)),
            Emotion::Happy => Some(("emotions.happy", 2.5)),
            Emotion::Excited => Some(("emotions.ecstatic", 3.0)),
            Emotion::Surprised => Some(("emotions.surprised", 3.0)),
            Emotion::Confused => Some(("emotions.confused", 2.0)),
            Emotion::Sad => Some(("emotions.sad", 5.0)),
            Emotion::Annoyed => Some(("emotions.angry", 2.5)),
            Emotion::Disgusted => Some(("emotions.disgusted", 2.5)),
            Emotion::Impatient => Some(("emotions.angry", 2.0)),
        };
        if let Some((key, dose)) = mood
            && intensity > 0.0
        {
            controls.insert(key, f64::from(intensity) * dose);
        }
        if self.emphasis {
            controls.insert("emphasis_nv_nodur.emphasis", EMPHASIS);
            controls.insert("mood.arousal", 1.0);
        }
        controls
    }
}

pub(crate) fn valid_companion_wording(text: &str) -> bool {
    valid_wording(std::iter::once(text), 0)
        && !text.contains(['\r', '\n', '`', '/', '\\', '@'])
        && !text.to_ascii_lowercase().contains("www.")
}

pub(crate) fn companion_utterance(
    model: VoiceModel,
    text: &str,
    emotion: Emotion,
) -> Option<Utterance> {
    valid_companion_wording(text).then(|| {
        let part = Part {
            text: text.to_owned(),
            emotion,
            ..Default::default()
        };
        Speech::request(model, &[part]).1
    })
}

#[cfg(feature = "brp")]
pub(crate) fn voice_preview(voice: &Voice, arguments: &str) -> Result<(), String> {
    let mut speech = Speech::parse(arguments)?;
    speech.join_opening();
    let (_, utterance) = Speech::request(voice.model(), &speech.parts);
    voice.preview(utterance)
}

#[cfg(feature = "brp")]
pub fn voice_reading(model: VoiceModel, arguments: &str) -> Result<Value, String> {
    let mut speech = Speech::parse(arguments)?;
    speech.join_opening();
    let (original, utterance) = Speech::request(model, &speech.parts);
    Ok(json!({
        "model": model,
        "original": original,
        "request": utterance.body,
        "original_offsets": utterance.original_offsets,
    }))
}

pub(super) fn voice_only(invocation: &ToolInvocation) -> bool {
    invocation.task.name == SPEAK_TOOL
        && Speech::parse(&invocation.arguments).is_ok_and(|speech| speech.voice_only)
}

pub(super) fn definition(
    voice: Arc<Voice>,
    desktop: Arc<super::computer::DesktopAccess>,
    computer: Arc<super::computer::SessionEnvironments>,
) -> ToolDefinition {
    ToolDefinition {
        declaration: json!({
            "type": "function", "name": SPEAK_TOOL, "strict": true,
            "description": "Speak once per request. Always send parts as a nonempty array of objects with text. Past calls hide their arguments as {}. Replaces speech across chats. Reports actual playback.",
            "parameters": {
                "type": "object", "additionalProperties": false,
                "required": ["opening", "voice_only", "screen_rect", "parts"],
                "properties": {
                    "opening": {"type":["string","null"],"maxLength": MAX_OPENING,"description":"First complete sentence for immediate verbatim speech, or null. Use null for screen pointing or a single part."},
                    "voice_only": {"type": "boolean", "description": "End turn without text if complete and no work remains."},
                    "screen_rect": {"type": ["array","null"], "items": {"type": "integer"}, "minItems": 4, "maxItems": 4,
                        "description": "Null unless pointing at speech start. [x,y,w,h] in this turn's latest screenshot pixels."},
                    "parts": {
                        "type": "array", "minItems": 1, "maxItems": MAX_PARTS,
                        "description": format!("Joined in order. Displayed and spoken text each have a {MAX_CHARACTERS}-character limit including opening. Split for pronunciation, delivery or doodle cues."),
                        "items": {"type": "object", "additionalProperties": false,
                            "required": ["text", "reading", "emotion", "intensity", "pace", "emphasis"],
                            "properties": {
                                "text": {"type": "string", "description": "Original wording shown in chat. Spoken verbatim unless reading is supplied."},
                                "reading": {"type": ["string","null"], "description": "How to say this entire part in context. Supply natural spoken Mandarin for numbers, versions or ambiguous terms. Use null when text already reads naturally."},
                                "emotion": {"type": "string", "enum": ["natural", "calm", "happy", "excited", "surprised", "confused", "sad", "annoyed", "disgusted", "impatient"]},
                                "intensity": {"type": ["number","null"], "minimum": 0, "maximum": 1},
                                "pace": {"type": "string", "enum": ["slow", "normal", "quick"]},
                                "emphasis": {"type": "boolean", "description": "Stress this word."}
                            }
                        }
                    }
                }
            }
        }),
        run: Arc::new(move |mut call, cancel, destination| {
            let voice = Arc::clone(&voice);
            let desktop = Arc::clone(&desktop);
            let computer = Arc::clone(&computer);
            Box::pin(async move {
                let parsed = Speech::parse(&call.arguments);
                let target = destination.clone();
                let origin = call.task.origin.clone();
                let source = agentelier_agent_desktop::doodle::Source {
                    session: origin.session,
                    turn: origin.turn,
                };
                let mut prefix = String::new();
                if let Some(lead) = &mut call.opening {
                    let matches = parsed
                        .as_ref()
                        .is_ok_and(|speech| speech.opening.as_ref() == Some(&lead.text));
                    if !matches || cancel.is_cancelled() {
                        lead.active.cancel();
                    }
                    prefix = match lead.played().await {
                        Ok(played) => played,
                        Err(reason) => {
                            return result(TaskExecution::Failed, json!({"error":reason}));
                        }
                    };
                    if lead.active.is_cancelled() {
                        desktop.doodles.finished(source, true);
                        let error = (!matches).then(|| {
                            parsed
                                .err()
                                .unwrap_or_else(|| "开场句与流式内容不一致。".to_owned())
                        });
                        return interrupted(prefix, error);
                    }
                }
                let mut speech = match parsed {
                    Ok(speech) => speech,
                    Err(reason) => return result(TaskExecution::Failed, json!({"error": reason})),
                };
                if call.opening.is_none() {
                    speech.join_opening();
                }
                let started = Instant::now();
                let (tail, utterance) = Speech::request(voice.model(), &speech.parts);
                let text = format!("{prefix}{tail}");
                let spoken = text.clone();
                let leading = prefix.chars().count();
                if let Some(rect) = speech.screen_rect {
                    let access = Arc::clone(&desktop);
                    let scheduled = tokio::task::spawn_blocking(move || {
                        computer.cue_rectangle(&access, source, rect)
                    })
                    .await
                    .unwrap_or_else(|error| panic!("Speech rectangle worker failed: {error}"));
                    if let Err(error) = scheduled {
                        return result(
                            TaskExecution::Failed,
                            json!({"error":error.code, "message":error.message, "played":""}),
                        );
                    }
                }
                let ends: Vec<_> = utterance.segments.iter().map(|s| s.end).collect();
                let cues = Arc::clone(&desktop);
                let mut previous_part = 0;
                let report = Box::new(move |characters| {
                    if previous_part == 0 {
                        tracing::debug!(session = %origin.session, turn = %origin.turn,
                            first_audio_ms = started.elapsed().as_millis(), "设备已开始播放助手语音");
                    }
                    let part = (1 + ends.partition_point(|&end| end <= characters)).min(ends.len());
                    if part > previous_part {
                        cues.doodles.speaking(source, part);
                        previous_part = part;
                    }
                    if characters > 0 {
                        target.speech_progress(
                            origin.session,
                            &origin.call_id,
                            spoken.chars().take(leading + characters).collect(),
                        );
                    }
                });
                let active = call
                    .opening
                    .as_ref()
                    .map_or_else(|| voice.reserve(&cancel), |lead| lead.active.clone());
                let playback = voice
                    .speak(call.task.origin.session, utterance, report, cancel, active)
                    .await;
                desktop.doodles.finished(
                    source,
                    playback
                        .as_ref()
                        .map_or(true, |progress| progress.interrupted),
                );
                let progress = match playback {
                    Ok(progress) => progress,
                    Err(reason) if !prefix.is_empty() => {
                        return interrupted(prefix, Some(reason.to_owned()));
                    }
                    Err(reason) => return result(TaskExecution::Failed, json!({"error": reason})),
                };
                let played: String = text.chars().take(leading + progress.characters).collect();
                let session = destination.snapshot();
                let duplicate = !progress.interrupted && session.turns.last().is_some_and(|turn| turn.messages.iter().rev()
                    .take_while(|message| !matches!(message, HistoryMessage::User(_)))
                    .any(|message| matches!(message, HistoryMessage::Assistant(reply)
                        if matches!(reply.result, ResponseResult::Completed(_)) && repeats_speech(&reply.text, &played))));
                let mut receipt = json!({"interrupted": progress.interrupted});
                if duplicate {
                    receipt["also_in_reply"] = json!(true);
                } else {
                    receipt["played"] = played.into();
                }
                result(TaskExecution::Succeeded, receipt)
            })
        }),
    }
}

fn interrupted(played: String, error: Option<String>) -> ToolResult {
    let mut receipt = json!({"interrupted":true, "played":played});
    if let Some(error) = error {
        receipt["error"] = error.into();
    }
    result(TaskExecution::Succeeded, receipt)
}

fn result(execution: TaskExecution, value: Value) -> ToolResult {
    ToolResult {
        execution,
        text: value.to_string(),
        resources: TaskResources::None,
        attachments: Vec::new(),
    }
}
