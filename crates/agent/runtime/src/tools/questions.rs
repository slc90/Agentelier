use super::{ToolDefinition, ToolResult};
use agentelier_agent_session_store::{
    Answers, QUESTION_TOOL, QuestionSet, SessionId, TaskExecution, TaskId, TaskResources,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) struct Inbox(Mutex<HashMap<SessionId, Arc<PendingQuestion>>>);

pub struct PendingQuestion {
    pub task: TaskId,
    pub set: QuestionSet,
    reply: Mutex<Option<oneshot::Sender<Answers>>>,
}

impl PartialEq for PendingQuestion {
    fn eq(&self, other: &Self) -> bool {
        self.task == other.task
    }
}
impl Eq for PendingQuestion {}

impl PendingQuestion {
    pub fn submit(&self, answers: Answers) -> bool {
        self.reply
            .lock()
            .unwrap_or_else(|error| panic!("Question reply poisoned: {error}"))
            .take()
            .is_some_and(|tx| tx.send(answers).is_ok())
    }
}

impl Inbox {
    pub(super) fn pending(&self) -> HashMap<SessionId, Arc<PendingQuestion>> {
        self.0
            .lock()
            .unwrap_or_else(|error| panic!("Question inbox poisoned: {error}"))
            .clone()
    }
}

pub(super) fn definition(inbox: &Arc<Inbox>) -> ToolDefinition {
    let inbox = Arc::clone(inbox);
    ToolDefinition {
        declaration: json!({
            "type":"function","name":QUESTION_TOOL,"async":true,"strict":true,
            "description":"Ask the user in their language for meaningful preferences or missing decisions you cannot discover. Group related questions in one card. Use async true. Continue independent work only. If waiting, end your response without a final answer. You will resume on submission. Answers correspond by position, null means skipped. Never ask for routine confirmations.",
            "parameters":{"type":"object","additionalProperties":false,"required":["questions"],"properties":{
                "questions":{"type":"array","minItems":1,"items":{
                    "type":"object","additionalProperties":false,"required":["prompt","multiple","options"],"properties":{
                        "prompt":{"type":"string"},"multiple":{"type":"boolean"},
                        "options":{"type":"array","description":"Short distinct choices, or [] for free text. The user can always add a note.","items":{
                            "type":"object","additionalProperties":false,"required":["label","description","recommended"],"properties":{
                                "label":{"type":"string"},"description":{"type":"string"},"recommended":{"type":"boolean"}
                            }
                        }}
                    }
                }}
            }}
        }),
        run: Arc::new(move |invocation, cancel, _| {
            let inbox = Arc::clone(&inbox);
            Box::pin(async move {
                let set = match QuestionSet::parse(&invocation.arguments) {
                    Ok(set) => set,
                    Err(error) => return result(TaskExecution::Failed, json!({"error":error})),
                };
                let origin = invocation.task.origin;
                let (tx, rx) = oneshot::channel();
                {
                    let mut pending = inbox
                        .0
                        .lock()
                        .unwrap_or_else(|error| panic!("Question inbox poisoned: {error}"));
                    if pending.contains_key(&origin.session) {
                        return result(
                            TaskExecution::Failed,
                            json!({"error":"当前会话已有待回答的问题。"}),
                        );
                    }
                    pending.insert(
                        origin.session,
                        Arc::new(PendingQuestion {
                            task: origin.task,
                            set,
                            reply: Mutex::new(Some(tx)),
                        }),
                    );
                }
                let output = tokio::select! {
                    biased;
                    answers=rx=>result(TaskExecution::Succeeded,json!(answers.unwrap_or_else(|error|panic!("Question sender lost: {error}")))),
                    ()=cancel.cancelled()=>result(TaskExecution::Cancelled,json!({"cancelled":true})),
                };
                inbox
                    .0
                    .lock()
                    .unwrap_or_else(|error| panic!("Question inbox poisoned: {error}"))
                    .remove(&origin.session);
                output
            })
        }),
    }
}

fn result(execution: TaskExecution, output: Value) -> ToolResult {
    ToolResult {
        execution,
        resources: TaskResources::None,
        text: output.to_string(),
        attachments: Vec::new(),
    }
}
