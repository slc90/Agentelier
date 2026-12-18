use super::{
    AttachmentCopy, Entry, MessageId, ReplyStatus, Session, SessionId, SessionStore, TurnId,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::PathBuf,
    sync::Arc,
};
use uuid::Uuid;

pub type TaskId = Uuid;
pub type ExecutionId = Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct TaskOrigin {
    pub session: SessionId,
    pub turn: TurnId,
    pub task: TaskId,
    pub execution: ExecutionId,
    pub call_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskExecution {
    Registered,
    WaitingForPermit,
    Running,
    Cancelling,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
    NotExecuted,
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskResources {
    None,
    Held,
    Releasing,
    ReleaseUnconfirmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultPersistence {
    Pending,
    Committed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestDelivery {
    Pending,
    Included,
    Succeeded,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ToolTask {
    pub origin: TaskOrigin,
    pub directory: Option<PathBuf>,
    pub execution: TaskExecution,
    pub resources: TaskResources,
    pub persistence: ResultPersistence,
    pub output_id: Option<Uuid>,
    pub delivery: RequestDelivery,
    #[serde(default)]
    pub started: bool,
    #[serde(default)]
    pub asynchronous: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_exit: Option<ProcessExit>,
    #[serde(skip)]
    pub(super) last_delivery_request: Option<MessageId>,
    #[serde(default)]
    pub result: Option<Arc<ToolResult>>,
    #[serde(default)]
    pub conflict: Option<Arc<ToolResult>>,
    #[serde(skip)]
    pub(super) result_offset: u64,
}

impl ToolTask {
    pub fn delivery_request(&self) -> Option<MessageId> {
        self.last_delivery_request
    }

    pub fn register(origin: TaskOrigin, directory: Option<PathBuf>) -> Self {
        Self {
            origin,
            directory,
            execution: TaskExecution::Registered,
            resources: TaskResources::None,
            persistence: ResultPersistence::Pending,
            output_id: None,
            delivery: RequestDelivery::Pending,
            started: false,
            asynchronous: false,
            name: String::new(),
            process_exit: None,
            last_delivery_request: None,
            result: None,
            conflict: None,
            result_offset: 0,
        }
    }
}

pub struct ToolAttachment {
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ProcessExit {
    pub process: Uuid,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub stopped: bool,
    pub release_error: Option<String>,
}

impl ProcessExit {
    pub(super) fn resources(&self) -> TaskResources {
        if self.release_error.is_some() {
            TaskResources::ReleaseUnconfirmed
        } else {
            TaskResources::None
        }
    }
}

pub struct ToolCompletion {
    pub origin: TaskOrigin,
    pub execution: TaskExecution,
    pub resources: TaskResources,
    pub text: String,
    pub attachments: Vec<ToolAttachment>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct StoredToolAttachment {
    pub mime: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ToolResult {
    pub execution: TaskExecution,
    pub resources: TaskResources,
    #[serde(deserialize_with = "super::StoredText::deserialize_tool")]
    pub text: super::StoredText,
    pub attachments: Vec<StoredToolAttachment>,
}

#[derive(Clone, Debug)]
pub struct ToolOutput {
    pub id: Uuid,
    pub origin: TaskOrigin,
    pub result: Arc<ToolResult>,
    pub after: ToolHistoryPosition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolHistoryPosition {
    TurnStarted(TurnId),
    Message(MessageId),
    TurnEnded(TurnId),
}

impl ToolOutput {
    pub fn wire_id(&self) -> String {
        format!("fco_{}", self.id.simple())
    }
}

impl Session {
    pub(super) fn check_response_tools(
        &self,
        turn: TurnId,
        reply: &super::Reply,
        tasks: &[ToolTask],
    ) -> io::Result<()> {
        use std::collections::HashSet;
        let mut call_ids = HashSet::new();
        let mut task_ids = HashSet::new();
        let mut executions = HashSet::new();
        for task in tasks {
            let origin = &task.origin;
            let existing = self.tool_tasks.values().any(|item| {
                item.origin.call_id == origin.call_id || item.origin.execution == origin.execution
            });
            if origin.session != self.id
                || origin.turn != turn
                || existing
                || self.tool_tasks.contains_key(&origin.task)
                || !call_ids.insert(&origin.call_id)
                || !task_ids.insert(origin.task)
                || !executions.insert(origin.execution)
                || !matches!(reply.result, super::ResponseResult::Completed(_))
                || !reply.context_items().iter().any(|item| {
                    item["type"] == "function_call"
                        && item["call_id"].as_str() == Some(&origin.call_id)
                })
            {
                return Err(invalid(origin, "模型响应的工具调用登记无效"));
            }
        }
        Ok(())
    }

    pub fn tool_tasks(&self) -> &BTreeMap<TaskId, ToolTask> {
        &self.tool_tasks
    }

    pub(super) fn check_tool_registration(&self, task: &ToolTask) -> io::Result<bool> {
        let origin = &task.origin;
        if self.tool_tasks.get(&origin.task) == Some(task) {
            return Ok(false);
        }
        if origin.session != self.id
            || origin.call_id.is_empty()
            || !self.has_tool_call(origin)
            || self.tool_tasks.contains_key(&origin.task)
            || self.tool_tasks.values().any(|existing| {
                existing.origin.call_id == origin.call_id
                    || existing.origin.execution == origin.execution
            })
        {
            return Err(invalid(origin, "工具调用登记无效"));
        }
        Ok(true)
    }

    fn has_tool_call(&self, origin: &TaskOrigin) -> bool {
        self.turns.iter().any(|turn| {
            turn.id == origin.turn
                && turn.messages.iter().any(|message| match message {
                    super::HistoryMessage::Assistant(reply) => {
                        matches!(reply.result, super::ResponseResult::Completed(_))
                            && reply.context_items().iter().any(|item| {
                                item["type"] == "function_call"
                                    && item["call_id"].as_str() == Some(&origin.call_id)
                            })
                    }
                    _ => false,
                })
        })
    }

    pub(super) fn apply_tool_registration(&mut self, task: ToolTask) {
        Arc::make_mut(&mut self.tool_tasks).insert(task.origin.task, task);
    }

    pub fn tool_outputs(&self) -> &[ToolOutput] {
        &self.tool_outputs
    }

    pub fn tool_delivery_error(&self) -> Option<&'static str> {
        if self.tool_tasks.values().any(|task| task.conflict.is_some()) {
            return Some("会话的工具结果存在冲突，无法继续发送。");
        }
        self.tool_tasks
            .values()
            .any(|task| task.persistence == ResultPersistence::Failed)
            .then_some("会话的工具结果未能可靠保存，无法继续发送。")
    }

    pub(super) fn find_task(&self, origin: &TaskOrigin) -> io::Result<&ToolTask> {
        self.tool_tasks
            .get(&origin.task)
            .filter(|task| &task.origin == origin)
            .ok_or_else(|| invalid(origin, "工具结果与登记来源不符"))
    }

    pub(super) fn check_result(
        &self,
        origin: &TaskOrigin,
        result: &ToolResult,
    ) -> io::Result<bool> {
        if matches!(
            result.execution,
            TaskExecution::Registered
                | TaskExecution::WaitingForPermit
                | TaskExecution::Running
                | TaskExecution::Cancelling
        ) {
            return Err(invalid(origin, "尚无执行终态"));
        }
        let task = self.find_task(origin)?;
        match task.result.as_deref() {
            Some(previous) if previous == result => Ok(false),
            Some(_) => Err(invalid(origin, "该任务已有不同的已保存结果")),
            None => Ok(true),
        }
    }

    pub(super) fn check_result_conflict(
        &self,
        origin: &TaskOrigin,
        result: &ToolResult,
    ) -> io::Result<bool> {
        let task = self.find_task(origin)?;
        if task
            .result
            .as_deref()
            .is_none_or(|existing| existing == result)
        {
            return Err(invalid(origin, "结果冲突记录无效"));
        }
        Ok(task.conflict.is_none())
    }

    pub(super) fn check_output(&self, origin: &TaskOrigin, id: Uuid) -> io::Result<bool> {
        let task = self.find_task(origin)?;
        if task.output_id == Some(id) {
            return Ok(false);
        }
        if task.output_id.is_some()
            || task.result.is_none()
            || task.conflict.is_some()
            || !self.has_tool_call(origin)
            || self.tool_outputs.iter().any(|item| item.id == id)
        {
            return Err(invalid(origin, "工具协议输出无效或已追加"));
        }
        Ok(true)
    }

    pub(super) fn update_tool_task(
        &mut self,
        origin: &TaskOrigin,
        update: impl FnOnce(&mut ToolTask),
    ) {
        let task = Arc::make_mut(&mut self.tool_tasks)
            .get_mut(&origin.task)
            .unwrap_or_else(|| panic!("Tool task {} disappeared during replay", origin.task));
        update(task);
    }

    pub(super) fn apply_tool_output(&mut self, origin: TaskOrigin, id: Uuid) {
        let turn = self
            .turns
            .last()
            .unwrap_or_else(|| panic!("Tool output has no session turn"));
        let after = if turn.status == ReplyStatus::Pending {
            turn.messages
                .last()
                .map_or(ToolHistoryPosition::TurnStarted(turn.id), |message| {
                    ToolHistoryPosition::Message(message.id())
                })
        } else {
            ToolHistoryPosition::TurnEnded(turn.id)
        };
        let result = self
            .find_task(&origin)
            .ok()
            .and_then(|task| task.result.clone())
            .unwrap_or_else(|| panic!("Committed result for {} disappeared", origin.task));
        self.update_tool_task(&origin, |task| task.output_id = Some(id));
        Arc::make_mut(&mut self.tool_outputs).push(ToolOutput {
            id,
            origin,
            result,
            after,
        });
    }
}

impl SessionStore {
    pub fn cancel_tool_execution(
        &self,
        session: &mut Session,
        origin: &TaskOrigin,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(
            session,
            Entry::ToolCancellationRequested {
                origin: origin.clone(),
            },
        )
    }

    pub fn record_process_exit(
        &self,
        session: &mut Session,
        origin: &TaskOrigin,
        exit: ProcessExit,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(
            session,
            Entry::ProcessExited {
                origin: origin.clone(),
                exit,
            },
        )
    }

    pub fn record_tool_task(&self, session: &mut Session, task: ToolTask) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(session, Entry::ToolTaskRegistered { task })
    }

    pub fn start_tool_execution(
        &self,
        session: &mut Session,
        origin: &TaskOrigin,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(
            session,
            Entry::ToolExecutionStarted {
                origin: origin.clone(),
            },
        )
    }

    pub fn queue_tool_execution(
        &self,
        session: &mut Session,
        origin: &TaskOrigin,
    ) -> io::Result<()> {
        let _guard = self.lock();
        self.commit_entry(
            session,
            Entry::ToolExecutionQueued {
                origin: origin.clone(),
            },
        )
    }

    pub fn save_tool_completion(
        &self,
        session: &mut Session,
        completion: ToolCompletion,
        append_output: bool,
    ) -> io::Result<()> {
        let ToolCompletion {
            origin,
            execution,
            resources,
            text,
            attachments,
        } = completion;
        let task = session.find_task(&origin)?;
        let mut result = ToolResult {
            execution,
            resources,
            text: text.into(),
            attachments: attachment_references(&origin, "tool", &attachments),
        };
        let conflict = if let Some(previous) = &task.result {
            previous.as_ref() != &result
                || !self.attachments_match(&origin, &result, &attachments)?
        } else {
            session.check_result(&origin, &result)?;
            false
        };
        if conflict {
            if task.conflict.is_some() {
                return Err(result_conflict());
            }
            result.attachments = attachment_references(&origin, "tool-conflict", &attachments);
        }
        let saved = self.save_tool_result(
            session,
            &origin,
            Arc::new(result),
            attachments,
            conflict,
            append_output,
        );
        if let Err(error) = &saved
            && error.kind() != io::ErrorKind::AlreadyExists
            && session.find_task(&origin)?.result.is_none()
        {
            let _guard = self.lock();
            let recorded = self.commit_entry(
                session,
                Entry::ToolResultSaveFailed {
                    origin: origin.clone(),
                    execution,
                    resources,
                    reason: error.to_string(),
                },
            );
            if let Err(reason) = recorded {
                tracing::error!(session = %origin.session, task_id = %origin.task, %reason,
                    "无法写入工具结果保存失败的记录");
                session.update_tool_task(&origin, |task| {
                    task.execution = execution;
                    task.resources = resources;
                    task.persistence = ResultPersistence::Failed;
                });
            }
        }
        saved?;
        if append_output {
            self.flush_tool_outputs(session)?;
        }
        Ok(())
    }

    fn save_tool_result(
        &self,
        session: &mut Session,
        origin: &TaskOrigin,
        result: Arc<ToolResult>,
        attachments: Vec<ToolAttachment>,
        conflict: bool,
        append_output: bool,
    ) -> io::Result<()> {
        for (reference, attachment) in result.attachments.iter().zip(attachments) {
            if let AttachmentCopy::Existing(mut file) =
                self.save_attachment(origin.session, &reference.source, &attachment.bytes)?
            {
                let mut existing = Vec::new();
                file.read_to_end(&mut existing)?;
                if existing != attachment.bytes {
                    return Err(invalid(origin, "同一附件标识的已保存内容不同"));
                }
            }
        }
        let _guard = self.lock();
        if conflict {
            self.commit_entry(
                session,
                Entry::ToolResultConflicted {
                    origin: origin.clone(),
                    result,
                },
            )?;
            return Err(result_conflict());
        }
        self.commit_record(
            session,
            Entry::ToolResultSaved {
                origin: origin.clone(),
                result,
            },
            append_output,
        )
    }

    fn attachments_match(
        &self,
        origin: &TaskOrigin,
        result: &ToolResult,
        attachments: &[ToolAttachment],
    ) -> io::Result<bool> {
        for (reference, attachment) in result.attachments.iter().zip(attachments) {
            let mut file = self
                .open_attachment(origin.session, &reference.source)?
                .ok_or_else(|| invalid(origin, "已提交工具结果缺少附件"))?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            if bytes != attachment.bytes {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn append_tool_output(
        &self,
        session: &mut Session,
        origin: &TaskOrigin,
    ) -> io::Result<Uuid> {
        let _guard = self.lock();
        self.append_tool_output_unlocked(session, origin)
    }

    fn append_tool_output_unlocked(
        &self,
        session: &mut Session,
        origin: &TaskOrigin,
    ) -> io::Result<Uuid> {
        let id = session
            .find_task(origin)?
            .output_id
            .unwrap_or_else(Uuid::new_v4);
        self.commit_entry(
            session,
            Entry::ToolOutputAppended {
                origin: origin.clone(),
                id,
            },
        )?;
        Ok(id)
    }

    pub fn flush_tool_outputs(&self, session: &mut Session) -> io::Result<()> {
        let _guard = self.lock();
        self.flush_tool_outputs_unlocked(session)
    }

    fn flush_tool_outputs_unlocked(&self, session: &mut Session) -> io::Result<()> {
        let mut pending: Vec<_> = session
            .tool_tasks()
            .values()
            .filter(|task| {
                task.result.is_some() && task.output_id.is_none() && task.conflict.is_none()
            })
            .map(|task| (task.result_offset, task.origin.clone()))
            .collect();
        pending.sort_unstable_by_key(|(offset, _)| *offset);
        for (_, origin) in pending {
            self.append_tool_output_unlocked(session, &origin)?;
        }
        Ok(())
    }

    pub fn record_tool_delivery(
        &self,
        session: &mut Session,
        request: MessageId,
        outputs: Vec<TaskId>,
        state: RequestDelivery,
    ) -> io::Result<()> {
        if outputs.is_empty() {
            return Ok(());
        }
        let _guard = self.lock();
        self.commit_entry(
            session,
            Entry::ToolDelivery {
                request,
                outputs,
                state,
            },
        )
    }

    pub(super) fn recover_tool_calls(&self, session: &mut Session) -> io::Result<()> {
        let unfinished: Vec<_> = session
            .tool_tasks()
            .values()
            .filter(|task| task.result.is_none() && task.output_id.is_none())
            .map(|task| (task.origin.clone(), task.started))
            .collect();
        for (origin, started) in unfinished {
            let (execution, text) = if started {
                (
                    TaskExecution::Unconfirmed,
                    "应用在可靠保存工具结果前中断。执行结果未知，副作用可能已经发生。",
                )
            } else {
                (
                    TaskExecution::NotExecuted,
                    "应用在启动工具前中断。该调用未执行。",
                )
            };
            self.commit_entry(
                session,
                Entry::ToolResultSaved {
                    origin,
                    result: Arc::new(ToolResult {
                        execution,
                        resources: TaskResources::None,
                        text: text.to_owned().into(),
                        attachments: Vec::new(),
                    }),
                },
            )?;
        }
        self.flush_tool_outputs_unlocked(session)?;
        let mut interrupted = BTreeMap::<MessageId, Vec<TaskId>>::new();
        for task in session.tool_tasks().values() {
            if task.delivery == RequestDelivery::Included {
                let request = task.last_delivery_request.unwrap_or_else(|| {
                    panic!("An included tool output has no originating request")
                });
                interrupted
                    .entry(request)
                    .or_default()
                    .push(task.origin.task);
            }
        }
        for (request, outputs) in interrupted {
            self.commit_entry(
                session,
                Entry::ToolDelivery {
                    request,
                    outputs,
                    state: RequestDelivery::Unknown,
                },
            )?;
        }
        Ok(())
    }
}

fn attachment_references(
    origin: &TaskOrigin,
    prefix: &str,
    attachments: &[ToolAttachment],
) -> Vec<StoredToolAttachment> {
    attachments
        .iter()
        .enumerate()
        .map(|(index, attachment)| StoredToolAttachment {
            mime: attachment.mime.clone(),
            source: format!("{prefix}:{}:{index}", origin.task),
        })
        .collect()
}

fn result_conflict() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "同一执行实例报告了不同的工具结果",
    )
}

fn invalid(origin: &TaskOrigin, reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{} ({} / {})", reason, origin.session, origin.task),
    )
}
