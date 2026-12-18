use agentelier_agent_models::AssistantPhase;
use agentelier_agent_session_store::{
    CollaborationContent, Collaborator, DelegationStatus, HistoryMessage, ResponseResult, Session,
    TaskExecution, Turn,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const NOTE_BYTES: usize = 4_096;
const USER_BYTES: usize = 1_024;
const UPDATE_BYTES: usize = 512;
const RECENT_ENTRIES: usize = 4;
const RECENT_TOOLS: usize = 8;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TaskProgress {
    goal: String,
    constraints: String,
    completed: String,
    remaining: String,
}

impl TaskProgress {
    pub const NAME: &'static str = "update_task_progress";

    pub fn parse(arguments: &str) -> Result<Self, String> {
        let note: Self = serde_json::from_str(arguments).map_err(|error| error.to_string())?;
        let bytes =
            note.goal.len() + note.constraints.len() + note.completed.len() + note.remaining.len();
        if note.goal.trim().is_empty() || bytes > NOTE_BYTES {
            return Err(format!(
                "请填写任务目标，进度正文合计不超过 {NOTE_BYTES} 字节。"
            ));
        }
        Ok(note)
    }

    pub fn snapshot(session: &Session) -> Option<String> {
        let turn = session.turns.last()?;
        let first = turn.first_user()?;
        let tasks: HashMap<_, _> = session
            .tool_tasks()
            .values()
            .filter(|task| task.origin.turn == turn.id)
            .map(|task| (task.origin.call_id.as_str(), task))
            .collect();
        let mut additions = Vec::new();
        let mut updates = Vec::new();
        let mut tools = Vec::new();
        let mut note = None;
        let mut pending = Vec::new();
        let mut pending_count = 0;
        for message in turn.messages.iter().rev() {
            let reply = match message {
                HistoryMessage::User(user)
                    if user.id != first.id && additions.len() < RECENT_ENTRIES =>
                {
                    additions.push(excerpt(&user.text, USER_BYTES));
                    continue;
                }
                HistoryMessage::Assistant(reply)
                    if matches!(reply.result, ResponseResult::Completed(_)) =>
                {
                    reply
                }
                _ => continue,
            };
            if updates.len() < RECENT_ENTRIES {
                for message in reply
                    .messages()
                    .iter()
                    .rev()
                    .filter(|message| {
                        message.phase == Some(AssistantPhase::Commentary)
                            && !message.text.is_empty()
                    })
                    .take(RECENT_ENTRIES - updates.len())
                {
                    updates.push(excerpt(&message.text, UPDATE_BYTES));
                }
            }
            for item in reply.context_items().iter().rev() {
                if item["type"] != "function_call" {
                    continue;
                }
                let Some(task) = item["call_id"].as_str().and_then(|id| tasks.get(id)) else {
                    continue;
                };
                if task.name == Self::NAME {
                    if note.is_none() && task.execution == TaskExecution::Succeeded {
                        let args = item["arguments"].as_str().unwrap_or_else(|| {
                            panic!("Missing saved progress arguments for {}", task.origin.task)
                        });
                        note = Some(Self::parse(args).unwrap_or_else(|error| {
                            panic!("Invalid saved task progress: {error}")
                        }));
                    }
                    continue;
                }
                let entries = if task.output_id.is_none() {
                    pending_count += 1;
                    &mut pending
                } else {
                    &mut tools
                };
                if entries.len() < RECENT_TOOLS {
                    let intent = item["arguments"]
                        .as_str()
                        .filter(|args| args.contains("task_intent"))
                        .and_then(|args| serde_json::from_str::<serde_json::Value>(args).ok())
                        .and_then(|args| {
                            args["task_intent"]
                                .as_str()
                                .map(|s| excerpt(s, UPDATE_BYTES))
                        });
                    entries.push(json!({"tool":excerpt(&task.name, UPDATE_BYTES), "state":task.execution, "intent":intent}));
                }
            }
        }
        additions.reverse();
        updates.reverse();
        tools.reverse();
        let mut report = json!({
            "initial_request": excerpt(&first.text, USER_BYTES),
            "recent_user_updates": additions,
            "last_saved_progress": note,
            "recent_commentary": updates,
            "recent_tools": tools,
            "pending_count": pending_count,
            "pending_tools": pending,
        });
        if let Some(delegations) = delegation_progress(session, turn) {
            report["delegations"] = delegations;
        }
        Some(format!(
            "本轮压缩时的进度快照（仅供续接，摘录可能不完整）。以最新用户要求和实际工具结果为准，勿重复已执行的操作。\n{report}"
        ))
    }
}

fn delegation_progress(session: &Session, turn: &Turn) -> Option<Value> {
    if session.delegations().is_empty() {
        return None;
    }
    let mut unfinished = Vec::new();
    let mut awaiting_report = HashSet::new();
    for task in session.delegations() {
        if task.parent_turn == turn.id && !task.status.is_terminal() {
            awaiting_report.insert(task.agent);
            unfinished.push(json!({
                "agent_id": task.agent, "task_id": task.id, "state": task.status.name(),
                "name": excerpt(&task.name, UPDATE_BYTES),
                "goal": excerpt(&task.instructions, USER_BYTES),
            }));
        }
    }
    let mut completed = Vec::new();
    let mut reports = Vec::new();
    for message in turn.messages.iter().rev() {
        let HistoryMessage::Collaboration(input) = message else {
            continue;
        };
        let Collaborator::Child(agent) = input.sender else {
            continue;
        };
        // Messages identify an agent, not a task. A follow-up may use the
        // same agent, so never treat a report as task completion.
        match &input.content {
            CollaborationContent::Message { text }
                if awaiting_report.remove(&agent) || reports.len() < RECENT_ENTRIES =>
            {
                reports.push(json!({
                    "agent_id": agent, "message": excerpt(text, UPDATE_BYTES),
                }));
            }
            CollaborationContent::TaskResult { result }
                if result.parent_turn == turn.id
                    && completed.len() < RECENT_ENTRIES
                    && let DelegationStatus::Completed(text) = &result.status =>
            {
                completed.push(json!({
                    "agent_id": agent, "task_id": result.task_id,
                    "name": excerpt(&result.name, UPDATE_BYTES),
                    "result": excerpt(text, USER_BYTES),
                }));
            }
            _ => {}
        }
    }
    if unfinished.is_empty() && completed.is_empty() && reports.is_empty() {
        return None;
    }
    completed.reverse();
    reports.reverse();
    Some(json!({
        "unfinished": unfinished,
        "recent_completed": completed,
        "recent_agent_messages": reports,
    }))
}

fn excerpt(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_owned();
    }
    let half = bytes / 2;
    format!(
        "{}…{}",
        &text[..text.floor_char_boundary(half)],
        &text[text.ceil_char_boundary(text.len() - half)..]
    )
}
