use agentelier_bridge_connection::{
    AssistantMessage, AssistantPhase, HistoryMessage, MessageId, Reply, ReplyStatus,
    ResponseResult, Session, SessionId, TurnId, UserMessage, WebCitation,
};
use agentelier_ui_chat_activity::{
    ChatActivity, CompactionTarget, MotionTarget, ReplyTarget, Stage,
};
use bevy::prelude::*;
use std::{borrow::Cow, collections::HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct SourceMessage {
    pub response: MessageId,
    pub output_index: Option<usize>,
}

#[derive(Clone, Copy, Component, PartialEq, Eq, Hash)]
pub(super) enum EntryKey {
    User(SessionId, MessageId),
    Preparing(SessionId, MessageId),
    Assistant(SessionId, SourceMessage),
    Question(SessionId, MessageId),
    Tool(SessionId, TurnId),
    Notice(SessionId, TurnId, NoticeStyle),
    Compaction(CompactionTarget),
}

impl EntryKey {
    fn placeholder(session: SessionId, response: MessageId) -> Self {
        Self::Assistant(
            session,
            SourceMessage {
                response,
                output_index: None,
            },
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NoticeStyle {
    Status,
    Assistant,
}

#[derive(Clone, Component, PartialEq, Eq)]
pub(super) struct ReplyLine {
    pub turn: TurnId,
    pub phase: Option<AssistantPhase>,
    pub sources: Vec<SourceMessage>,
    pub citations: Vec<crate::citations::Source>,
    pub terminal: bool,
    pub speech: bool,
}

#[derive(Component, PartialEq, Eq)]
pub(super) struct LiveReply {
    pub target: ReplyTarget,
    pub prefix: String,
}

pub(super) struct Entry<'a> {
    pub key: EntryKey,
    pub calls: Vec<crate::work_log::Call<'a>>,
    pub question: Option<(&'a str, Option<&'a str>)>,
    pub replaces: [Option<EntryKey>; 2],
    pub turn: Option<TurnId>,
    pub screenshots: &'a [agentelier_bridge_connection::UserScreenshot],
    pub documents: &'a [agentelier_bridge_connection::UserDocument],
    pub audios: &'a [agentelier_bridge_connection::UserAudio],
    pub text: Cow<'a, str>,
    pub annotations: Vec<WebCitation<'a>>,
    pub line: Option<ReplyLine>,
    pub live: Option<LiveReply>,
    pub motion: Option<(MotionTarget, Stage)>,
}

impl<'a> Entry<'a> {
    fn simple(key: EntryKey, turn: Option<TurnId>, text: &'a str) -> Self {
        Self {
            key,
            calls: Vec::new(),
            question: None,
            replaces: [None; 2],
            turn,
            screenshots: &[],
            documents: &[],
            audios: &[],
            text: Cow::Borrowed(text),
            annotations: Vec::new(),
            line: None,
            live: None,
            motion: None,
        }
    }

    fn user(id: SessionId, turn: Option<TurnId>, user: &'a UserMessage) -> Self {
        Self {
            screenshots: &user.screenshots,
            documents: &user.documents,
            audios: &user.audios,
            ..Self::simple(EntryKey::User(id, user.id), turn, &user.text)
        }
    }
}

pub(super) fn project<'a>(
    session: &'a Session,
    requests: &'a ChatActivity,
    mounted: &HashMap<EntryKey, Entity>,
) -> Vec<Entry<'a>> {
    let mut entries = Vec::new();
    let receipts = agentelier_bridge_connection::speech_receipts(session);
    let mut working = None;
    let active = requests.background().using_tools.get(&session.id);
    let tasks: HashMap<_, _> = session
        .tool_tasks()
        .values()
        .map(|t| (t.origin.call_id.as_str(), t))
        .collect();
    let pending = requests.pending(session.id);
    let mut later_users = pending.len()
        + session
            .turns
            .iter()
            .flat_map(|turn| &turn.messages)
            .filter(|message| matches!(message, HistoryMessage::User(_)))
            .count();
    for turn in &session.turns {
        let mut calls = Vec::new();
        let mut reply_start = entries.len();
        let streaming = requests.response_messages(session.id, turn.id);
        let mut placeholder = turn
            .first_user()
            .map(|user| EntryKey::Preparing(session.id, user.id));
        for entry in &turn.messages {
            match entry {
                HistoryMessage::User(user) => {
                    if matches!(placeholder, Some(EntryKey::Assistant(..))) {
                        placeholder = None;
                    }
                    entries.push(Entry::user(session.id, Some(turn.id), user));
                    reply_start = entries.len();
                    later_users -= 1;
                }
                HistoryMessage::Assistant(reply) => {
                    for item in reply.context_items() {
                        if item["type"] == "function_call"
                            && let Some(&task) =
                                item["call_id"].as_str().and_then(|id| tasks.get(id))
                            && task.origin.turn == turn.id
                            && !matches!(
                                task.name.as_str(),
                                agentelier_bridge_connection::SPEAK_TOOL
                                    | agentelier_bridge_connection::QUESTION_TOOL
                            )
                        {
                            calls.push(crate::work_log::Call {
                                task,
                                args: item["arguments"].as_str(),
                                active: active.is_some_and(|ids| ids.contains(&task.origin.task)),
                            });
                        }
                    }
                    // A background tool snapshot may precede the response's own handoff.
                    if streaming.is_some_and(|(response, _)| response == reply.id) {
                        continue;
                    }
                    let failed = matches!(reply.result, ResponseResult::Failed(_));
                    let stage = requests.stage(session.id, reply.id, &reply.text);
                    let mut messages = if failed && later_users != 0 {
                        Cow::Borrowed(&[][..])
                    } else {
                        reply.messages()
                    };
                    let mut speech = false;
                    for (index, item) in reply.context_items().iter().enumerate() {
                        if item["type"] == "function_call"
                            && item["name"] == agentelier_bridge_connection::SPEAK_TOOL
                            && let Some(call) = item["call_id"].as_str()
                            && let Some(text) = receipts
                                .get(call)
                                .map(String::as_str)
                                .or_else(|| requests.speech(session.id, call))
                            && !text.is_empty()
                            && !agentelier_bridge_connection::repeats_speech(&reply.text, text)
                        {
                            speech = true;
                            messages.to_mut().push(AssistantMessage {
                                output_index: Some(index),
                                phase: Some(AssistantPhase::FinalAnswer),
                                text: text.to_owned(),
                            });
                        }
                    }
                    if stage == Stage::Hidden
                        && messages.iter().all(|message| message.text.is_empty())
                    {
                        // Multiple empty requests can finish between two renders.
                        let key = EntryKey::placeholder(session.id, reply.id);
                        if mounted.contains_key(&key) {
                            placeholder = Some(key);
                        }
                    } else {
                        push_response(
                            &mut entries,
                            turn.id,
                            ReplyTarget {
                                session: session.id,
                                response: reply.id,
                            },
                            messages,
                            speech,
                            placeholder.take(),
                            stage,
                            false,
                            (turn.status != ReplyStatus::Pending).then_some(reply),
                        );
                    }
                    for item in reply.context_items() {
                        if item["type"] == "function_call"
                            && item["name"] == agentelier_bridge_connection::QUESTION_TOOL
                            && let Some(task) =
                                item["call_id"].as_str().and_then(|id| tasks.get(id))
                            && task.name == agentelier_bridge_connection::QUESTION_TOOL
                            && task.result.is_some()
                            && task.execution != agentelier_bridge_connection::TaskExecution::Failed
                            && let Some(args) = item["arguments"].as_str()
                        {
                            let mut entry = Entry::simple(
                                EntryKey::Question(session.id, task.origin.task),
                                Some(turn.id),
                                "",
                            );
                            let answers = task
                                .result
                                .as_ref()
                                .filter(|r| {
                                    r.execution
                                        == agentelier_bridge_connection::TaskExecution::Succeeded
                                })
                                .map(|r| r.text.as_str());
                            entry.question = Some((args, answers));
                            entries.push(entry);
                            placeholder = None;
                        }
                    }
                }
                HistoryMessage::Collaboration(_) => {}
            }
        }
        if let Some((response, messages)) = streaming {
            let opening = requests
                .opening(session.id, response)
                .filter(|text| !text.is_empty());
            let mut messages = Cow::Borrowed(messages);
            if let Some(text) = opening {
                messages.to_mut().push(AssistantMessage {
                    output_index: None,
                    phase: Some(AssistantPhase::FinalAnswer),
                    text: text.to_owned(),
                });
            }
            let stage = requests.stage(
                session.id,
                response,
                messages
                    .iter()
                    .find(|message| !message.text.is_empty())
                    .map_or("", |message| &message.text),
            );
            push_response(
                &mut entries,
                turn.id,
                ReplyTarget {
                    session: session.id,
                    response,
                },
                messages,
                opening.is_some(),
                placeholder,
                stage,
                opening.is_none(),
                None,
            );
        }
        let notice = match &turn.status {
            ReplyStatus::Interrupted => Some("回复已中断"),
            ReplyStatus::Stopped => Some("回复已停止"),
            ReplyStatus::Failed(reason)
                if !session
                    .send_restriction()
                    .is_some_and(|limit| limit.message() == reason) =>
            {
                Some(reason.as_str())
            }
            _ => None,
        };
        if let Some(text) = notice {
            let style = if matches!(turn.status, ReplyStatus::Stopped | ReplyStatus::Failed(_))
                && !entries[reply_start..]
                    .iter()
                    .any(|entry| matches!(entry.key, EntryKey::Assistant(..)))
            {
                NoticeStyle::Assistant
            } else {
                NoticeStyle::Status
            };
            entries.push(Entry::simple(
                EntryKey::Notice(session.id, turn.id, style),
                Some(turn.id),
                text,
            ));
        }
        if !calls.is_empty() {
            if calls.iter().any(|call| call.active) {
                working = Some(entries.len());
            }
            let mut log = Entry::simple(EntryKey::Tool(session.id, turn.id), Some(turn.id), "");
            log.calls = calls;
            entries.push(log);
        }
    }
    // Only the latest active turn carries the shared keyboard animation.
    let working = working.map(|index| entries.remove(index));
    entries.extend(
        pending
            .iter()
            .map(|user| Entry::user(session.id, None, user)),
    );
    if let Some(user) = requests.preparing_user(session.id) {
        let mut preparation = Entry::simple(EntryKey::Preparing(session.id, user), None, "");
        let stage = if requests
            .compactions(session.id)
            .any(|activity| activity.stage == Stage::Compacting)
        {
            Stage::Hidden
        } else {
            Stage::Thinking { returning: false }
        };
        preparation.motion = Some((MotionTarget::Preparing, stage));
        entries.push(preparation);
    }
    for activity in requests.compactions(session.id) {
        let target = activity.target;
        let position = activity
            .after_reply
            .and_then(|reply| {
                entries.iter().rposition(|entry| {
                    entry.key == EntryKey::placeholder(session.id, reply)
                        || entry.line.as_ref().is_some_and(|line| {
                            line.sources.iter().any(|source| source.response == reply)
                        })
                })
            })
            .or_else(|| {
                entries
                    .iter()
                    .rposition(|entry| entry.turn == Some(target.turn))
            })
            .map(|index| index + 1)
            .unwrap_or(entries.len());
        let mut entry = Entry::simple(
            EntryKey::Compaction(target),
            Some(target.turn),
            "正在压缩上下文…",
        );
        entry.motion = Some((MotionTarget::Compaction(target), activity.stage));
        entries.insert(position, entry);
    }
    if let Some(mut entry) = working {
        entry.motion = Some((MotionTarget::Tool(session.id), Stage::UsingTools));
        entries.push(entry);
    }
    entries
}

fn push_response<'a>(
    entries: &mut Vec<Entry<'a>>,
    turn: TurnId,
    target: ReplyTarget,
    messages: Cow<'a, [AssistantMessage]>,
    speech: bool,
    placeholder: Option<EntryKey>,
    stage: Stage,
    active: bool,
    completed: Option<&'a Reply>,
) {
    let terminal = completed.is_some();
    let empty = EntryKey::placeholder(target.session, target.response);
    let visible = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| !message.text.is_empty());
    if visible.clone().next().is_none() {
        if let Some(entry) = entries.last_mut()
            && entry
                .line
                .as_ref()
                .is_some_and(|line| line.turn == turn && line.speech)
        {
            entry.motion = Some((MotionTarget::Reply(target), stage));
            return;
        }
        let mut entry = Entry::simple(empty, Some(turn), "");
        entry.replaces[0] = placeholder;
        entry.motion = Some((MotionTarget::Reply(target), stage));
        entries.push(entry);
        return;
    }
    for (index, (position, message)) in visible.enumerate() {
        let annotations = completed.map_or_else(Vec::new, |reply| reply.web_citations(message));
        let source = SourceMessage {
            response: target.response,
            output_index: message.output_index,
        };
        if let Some(entry) = entries.last_mut()
            && let Some(line) = &mut entry.line
            && line.turn == turn
            && (line.speech
                || speech
                || (message.phase == Some(AssistantPhase::FinalAnswer)
                    && line.phase == message.phase))
        {
            if line.speech
                && agentelier_bridge_connection::repeats_speech(&message.text, &entry.text)
            {
                entry.text.to_mut().clear();
                entry.annotations.clear();
            }
            if !entry.text.is_empty()
                && (speech
                    || line
                        .sources
                        .last()
                        .is_some_and(|last| last.response != target.response))
            {
                entry.text.to_mut().push_str("\n\n");
            }
            if active && entry.live.is_none() {
                entry.live = Some(LiveReply {
                    target,
                    prefix: entry.text.to_string(),
                });
            }
            line.speech |= speech;
            line.sources.push(source);
            line.terminal = terminal;
            let base = entry.text.len();
            entry
                .annotations
                .extend(annotations.into_iter().map(|mut annotation| {
                    annotation.range = base + annotation.range.start..base + annotation.range.end;
                    annotation
                }));
            entry.text.to_mut().push_str(&message.text);
            continue;
        }
        entries.push(Entry {
            key: EntryKey::Assistant(target.session, source),
            calls: Vec::new(),
            question: None,
            replaces: if index == 0 {
                [Some(empty), placeholder]
            } else {
                [None; 2]
            },
            turn: Some(turn),
            screenshots: &[],
            documents: &[],
            audios: &[],
            annotations,
            text: match &messages {
                Cow::Borrowed(slice) => Cow::Borrowed(&slice[position].text),
                Cow::Owned(_) => Cow::Owned(message.text.clone()),
            },
            line: Some(ReplyLine {
                turn,
                phase: message.phase,
                sources: vec![source],
                citations: Vec::new(),
                speech,
                terminal,
            }),
            live: active.then(|| LiveReply {
                target,
                prefix: String::new(),
            }),
            motion: Some((MotionTarget::Reply(target), Stage::Hidden)),
        });
    }
    if let Some(entry) = entries.last_mut() {
        entry.motion = Some((MotionTarget::Reply(target), stage));
    }
}
