use super::{
    CollaborationInput, Collaborator, ContextEvent, DelegatedTask, DelegationKind,
    DelegationStatus, FILE_SHARE_READ, HistoryMessage, MessageId, Reply, ReplyArtifact,
    ReplyArtifactVersion, ReplyStatus, RequestDelivery, ResultPersistence, Session, SessionId,
    SessionName, SessionStore, SliderArtifact, SliderVersion, TaskExecution, TaskId, TaskOrigin,
    TaskResources, ToolResult, ToolTask, Turn, TurnId, UserMessage, removal,
};
use agentelier_agent_models::SubagentSelection;
use agentelier_agent_projects::ProjectInstructions;
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    sync::Arc,
};

pub(super) mod memory;

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Entry {
    ProjectInstructionsInitialized {
        instructions: Arc<ProjectInstructions>,
    },
    TurnStarted {
        turn: TurnId,
    },
    UserAccepted {
        turn: TurnId,
        message: UserMessage,
        updated_at: u64,
    },
    ResponseRecorded {
        turn: TurnId,
        reply: Reply,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tasks: Vec<ToolTask>,
    },
    ToolTaskRegistered {
        task: ToolTask,
    },
    ToolExecutionStarted {
        origin: TaskOrigin,
    },
    ToolExecutionQueued {
        origin: TaskOrigin,
    },
    ToolCancellationRequested {
        origin: TaskOrigin,
    },
    ProcessExited {
        origin: TaskOrigin,
        exit: super::ProcessExit,
    },
    ToolResultSaved {
        origin: TaskOrigin,
        result: Arc<ToolResult>,
    },
    ToolResultSaveFailed {
        origin: TaskOrigin,
        execution: TaskExecution,
        resources: TaskResources,
        reason: String,
    },
    ToolResultConflicted {
        origin: TaskOrigin,
        result: Arc<ToolResult>,
    },
    ToolOutputAppended {
        origin: TaskOrigin,
        id: uuid::Uuid,
    },
    ToolDelivery {
        request: MessageId,
        outputs: Vec<TaskId>,
        state: RequestDelivery,
    },
    TurnEnded {
        turn: TurnId,
        status: ReplyStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ended_at: Option<u64>,
    },
    DelegationRegistered {
        task: DelegatedTask,
    },
    SubagentSelectionChanged {
        selection: SubagentSelection,
    },
    DelegationStarted {
        task: TaskId,
    },
    DelegationFinished {
        task: TaskId,
        status: DelegationStatus,
    },
    CollaborationSent {
        input: CollaborationInput,
    },
    CollaborationAccepted {
        turn: TurnId,
        input: CollaborationInput,
    },
    CollaborationDelivered {
        recipient: Collaborator,
        inputs: Vec<MessageId>,
    },
    SliderDefined {
        artifact: SliderArtifact,
    },
    ReplyArtifactDefined {
        artifact: ReplyArtifact,
    },
    ReplyArtifactRevised {
        artifact: ReplyArtifact,
    },
    ReplyArtifactStateSaved {
        version: ReplyArtifactVersion,
        state: serde_json::Value,
    },
    SliderRevised {
        artifact: SliderArtifact,
    },
    SliderValueSaved {
        version: SliderVersion,
        value: f64,
    },
    Name {
        name: SessionName,
    },
    Archive {
        archived: bool,
    },
}

impl Entry {
    pub(super) fn execution_name(&self) -> &'static str {
        match self {
            Self::ProjectInstructionsInitialized { .. } => "project_instructions_initialized",
            Self::TurnStarted { .. } => "turn_started",
            Self::UserAccepted { .. } => "user_accepted",
            Self::ResponseRecorded { .. } => "response_recorded",
            Self::TurnEnded { .. } => "turn_ended",
            _ => unreachable!("Expected an execution event"),
        }
    }

    fn changes(&self, session: &Session) -> io::Result<bool> {
        match self {
            Self::ProjectInstructionsInitialized { .. } => {
                Ok(session.project_instructions.is_none())
            }
            Self::TurnStarted { turn } => {
                if session.turns.iter().any(|existing| existing.id == *turn)
                    || session
                        .turns
                        .last()
                        .is_some_and(|last| last.status == ReplyStatus::Pending)
                {
                    return Err(invalid(format!("无法启动轮次 {turn}")));
                }
                Ok(true)
            }
            Self::UserAccepted { turn, .. } | Self::ResponseRecorded { turn, .. } => {
                if session
                    .turns
                    .last()
                    .is_some_and(|last| last.id == *turn && last.status == ReplyStatus::Pending)
                {
                    if let Self::ResponseRecorded { reply, tasks, .. } = self {
                        session.check_response_tools(*turn, reply, tasks)?;
                    }
                    Ok(true)
                } else {
                    Err(invalid(format!("找不到活动轮次 {turn}")))
                }
            }
            Self::TurnEnded { turn, status, .. } => {
                if *status == ReplyStatus::Pending
                    || !session
                        .turns
                        .iter()
                        .any(|item| item.id == *turn && item.status == ReplyStatus::Pending)
                {
                    return Err(invalid(format!("轮次 {turn} 的结束记录无效")));
                }
                Ok(true)
            }
            Self::ToolTaskRegistered { task } => session.check_tool_registration(task),
            Self::DelegationRegistered { task } => {
                let known = session.knows_collaborator(Collaborator::Child(task.agent));
                let valid_start = match task.kind {
                    DelegationKind::Initial => !known && task.status == DelegationStatus::Running,
                    DelegationKind::FollowUp => known && task.status == DelegationStatus::Queued,
                };
                if !valid_start
                    || !session.turns.last().is_some_and(|turn| {
                        turn.id == task.parent_turn && turn.status == ReplyStatus::Pending
                    })
                    || session
                        .delegations()
                        .iter()
                        .any(|existing| existing.id == task.id)
                {
                    return Err(invalid(format!("无法接纳子任务 {}", task.id)));
                }
                Ok(true)
            }
            Self::DelegationStarted { task } => {
                let queued = session
                    .delegations()
                    .iter()
                    .find(|entry| entry.id == *task && entry.status == DelegationStatus::Queued)
                    .ok_or_else(|| invalid(format!("找不到排队的子任务 {task}")))?;
                if session.delegations().iter().any(|entry| {
                    entry.agent == queued.agent && entry.status == DelegationStatus::Running
                }) {
                    return Err(invalid(format!("子 Agent {} 已有活动任务", queued.agent)));
                }
                Ok(true)
            }
            Self::DelegationFinished { task, status } => {
                let previous = &session
                    .delegations()
                    .iter()
                    .find(|entry| entry.id == *task)
                    .ok_or_else(|| invalid(format!("找不到子任务 {task}")))?
                    .status;
                if !status.is_terminal() || (previous.is_terminal() && previous != status) {
                    return Err(invalid(format!("子任务 {task} 的结束记录无效")));
                }
                Ok(previous != status)
            }
            Self::CollaborationSent { input } => {
                if input.sender == input.recipient
                    || !session.knows_collaborator(input.sender)
                    || !session.knows_collaborator(input.recipient)
                    || session.inbox.iter().any(|entry| entry.input.id == input.id)
                {
                    return Err(invalid(format!("协作消息 {} 的接纳记录无效", input.id)));
                }
                Ok(true)
            }
            Self::CollaborationAccepted { turn, input } => {
                if !session.turns.last().is_some_and(|active| {
                    active.id == *turn && active.status == ReplyStatus::Pending
                }) {
                    return Err(invalid(format!("无法向轮次 {turn} 交付协作消息")));
                }
                Ok(!session.has_collaboration_input(input.id))
            }
            Self::CollaborationDelivered { recipient, inputs } => {
                let mut changed = false;
                for id in inputs {
                    let entry = session
                        .inbox
                        .iter()
                        .find(|entry| entry.input.id == *id && entry.input.recipient == *recipient)
                        .ok_or_else(|| invalid(format!("找不到待交付的协作消息 {id}")))?;
                    changed |= !entry.delivered;
                }
                Ok(changed)
            }
            Self::ToolCancellationRequested { origin } => {
                let task = session.find_task(origin)?;
                Ok(task.result.is_none() && task.execution != TaskExecution::Cancelling)
            }
            Self::ProcessExited { origin, exit } => {
                let task = session.find_task(origin)?;
                if !task.started
                    || task
                        .process_exit
                        .as_ref()
                        .is_some_and(|previous| previous != exit)
                {
                    return Err(invalid(format!(
                        "工具 {} 关联的进程退出记录无效",
                        origin.task
                    )));
                }
                Ok(task.process_exit.is_none())
            }
            Self::ToolExecutionQueued { origin } => {
                if session.find_task(origin)?.execution != TaskExecution::Registered {
                    return Err(invalid(format!(
                        "工具任务 {} 无法进入许可队列",
                        origin.task
                    )));
                }
                Ok(true)
            }
            Self::ToolExecutionStarted { origin } => {
                let task = session.find_task(origin)?;
                if task.started || task.result.is_some() {
                    return Err(invalid(format!("工具任务 {} 已启动或结束", origin.task)));
                }
                Ok(true)
            }
            Self::ToolResultSaved { origin, result } => session.check_result(origin, result),
            Self::ToolResultSaveFailed { origin, .. } => {
                Ok(session.find_task(origin)?.result.is_none())
            }
            Self::ToolResultConflicted { origin, result } => {
                session.check_result_conflict(origin, result)
            }
            Self::ToolOutputAppended { origin, id } => session.check_output(origin, *id),
            Self::ToolDelivery {
                request,
                outputs,
                state,
            } => {
                if *state == RequestDelivery::Pending
                    || outputs.is_empty()
                    || outputs.iter().any(|id| {
                        session
                            .tool_tasks()
                            .get(id)
                            .is_none_or(|task| task.output_id.is_none())
                    })
                {
                    return Err(invalid(format!("请求 {request} 的工具交付记录无效")));
                }
                Ok(true)
            }
            Self::ReplyArtifactDefined { artifact } => {
                if artifact.origin.session != session.id
                    || artifact.version != 1
                    || session.reply_artifact(artifact.id).is_some()
                {
                    return Err(invalid(format!(
                        "交互产物 {} 的初始定义记录无效",
                        artifact.id
                    )));
                }
                Ok(true)
            }
            Self::ReplyArtifactStateSaved { version, state } => {
                let artifact = session
                    .reply_artifact(version.artifact)
                    .filter(|artifact| {
                        version.session == session.id && artifact.version == version.version
                    })
                    .ok_or_else(|| {
                        invalid(format!("交互产物 {} 的状态版本无效", version.artifact))
                    })?;
                Ok(artifact.saved_state.as_ref() != Some(state))
            }
            Self::ReplyArtifactRevised { artifact } => {
                let valid = session.reply_artifact(artifact.id).is_some_and(|previous| {
                    previous.origin == artifact.origin
                        && previous.version.checked_add(1) == Some(artifact.version)
                        && artifact.saved_state.is_some()
                });
                if !valid {
                    return Err(invalid(format!(
                        "交互产物 {} 的定义更新记录无效",
                        artifact.id
                    )));
                }
                Ok(true)
            }
            Self::SliderDefined { artifact } => {
                if artifact.origin.session != session.id
                    || artifact.version != 1
                    || session.slider(artifact.id).is_some()
                {
                    return Err(invalid(format!("滑块 {} 的初始定义记录无效", artifact.id)));
                }
                Ok(true)
            }
            Self::SliderRevised { artifact } => {
                let accepted = session.slider(artifact.id).is_some_and(|previous| {
                    previous.origin == artifact.origin
                        && previous.version.checked_add(1) == Some(artifact.version)
                        && artifact.saved_value.is_some()
                });
                if !accepted {
                    return Err(invalid(format!("滑块 {} 的定义更新记录无效", artifact.id)));
                }
                Ok(true)
            }
            Self::SliderValueSaved { version, value } => {
                let artifact = session
                    .slider(version.artifact)
                    .filter(|artifact| {
                        version.session == session.id && artifact.version == version.version
                    })
                    .ok_or_else(|| {
                        invalid(format!("滑块 {} 的当前值记录版本无效", version.artifact))
                    })?;
                Ok(artifact.saved_value != Some(*value))
            }
            Self::Name { name } => Ok(session.name.as_ref() != Some(name)),
            Self::SubagentSelectionChanged { selection } => {
                Ok(session.selection.subagent.as_ref() != Some(selection))
            }
            Self::Archive { archived } => Ok(session.archived != *archived),
        }
    }

    fn apply(self, session: &mut Session) {
        match self {
            Self::ProjectInstructionsInitialized { instructions } => {
                session.project_instructions = Some(instructions);
                session.project_instructions_after_turns = session.turns.len();
            }
            Self::TurnStarted { turn } => session.turns.push(Arc::new(Turn::start(turn))),
            Self::UserAccepted {
                message,
                updated_at,
                ..
            } => {
                if session
                    .name
                    .as_ref()
                    .is_some_and(|name| name.source == super::NameSource::Temporary)
                    && session.turns.iter().all(|turn| turn.first_user().is_none())
                {
                    session.name = Some(SessionName::temporary(message.title_text()));
                }
                last_turn(session)
                    .messages
                    .push(HistoryMessage::User(message));
                session.updated_at = updated_at;
            }
            Self::ResponseRecorded { reply, tasks, .. } => {
                last_turn(session)
                    .messages
                    .push(HistoryMessage::Assistant(reply));
                for task in tasks {
                    session.apply_tool_registration(task);
                }
            }
            Self::ToolTaskRegistered { task } => session.apply_tool_registration(task),
            Self::DelegationRegistered { task } => {
                Arc::make_mut(&mut session.delegations).push(task)
            }
            Self::DelegationStarted { task } => {
                Arc::make_mut(&mut session.delegations)
                    .iter_mut()
                    .find(|entry| entry.id == task)
                    .unwrap_or_else(|| panic!("Unknown queued delegation {task}"))
                    .status = DelegationStatus::Running;
            }
            Self::DelegationFinished { task, status } => {
                let finished = Arc::make_mut(&mut session.delegations)
                    .iter_mut()
                    .find(|entry| entry.id == task)
                    .unwrap_or_else(|| panic!("Result for unknown delegation {task}"));
                finished.status = status;
                Arc::make_mut(&mut session.inbox).push(super::collaboration::InboxEntry {
                    input: CollaborationInput::for_result(finished),
                    delivered: false,
                });
            }
            Self::CollaborationSent { input } => {
                Arc::make_mut(&mut session.inbox).push(super::collaboration::InboxEntry {
                    input,
                    delivered: false,
                });
            }
            Self::CollaborationAccepted { input, .. } => {
                last_turn(session)
                    .messages
                    .push(HistoryMessage::Collaboration(input));
            }
            Self::CollaborationDelivered { recipient, inputs } => {
                for entry in Arc::make_mut(&mut session.inbox) {
                    if entry.input.recipient == recipient && inputs.contains(&entry.input.id) {
                        entry.delivered = true;
                    }
                }
            }
            Self::ToolCancellationRequested { origin } => {
                session.update_tool_task(&origin, |task| {
                    task.execution = TaskExecution::Cancelling;
                })
            }
            Self::ProcessExited { origin, exit } => session.update_tool_task(&origin, |task| {
                task.resources = exit.resources();
                task.process_exit = Some(exit);
            }),
            Self::ToolExecutionQueued { origin } => session.update_tool_task(&origin, |task| {
                task.execution = TaskExecution::WaitingForPermit;
            }),
            Self::ToolExecutionStarted { origin } => session.update_tool_task(&origin, |task| {
                task.started = true;
                task.execution = TaskExecution::Running;
            }),
            Self::ToolResultSaved { origin, result } => {
                let offset = session.log_bytes;
                session.update_tool_task(&origin, |task| {
                    task.execution = result.execution;
                    task.resources = task
                        .process_exit
                        .as_ref()
                        .map_or(result.resources, super::ProcessExit::resources);
                    task.persistence = ResultPersistence::Committed;
                    task.result = Some(result);
                    task.result_offset = offset;
                });
            }
            Self::ToolResultSaveFailed {
                origin,
                execution,
                resources,
                ..
            } => session.update_tool_task(&origin, |task| {
                task.execution = execution;
                task.resources = resources;
                task.persistence = ResultPersistence::Failed;
            }),
            Self::ToolResultConflicted { origin, result } => {
                session.update_tool_task(&origin, |task| {
                    task.conflict = Some(result);
                })
            }
            Self::ToolOutputAppended { origin, id } => session.apply_tool_output(origin, id),
            Self::ToolDelivery {
                request,
                outputs,
                state,
            } => {
                let tasks = Arc::make_mut(&mut session.tool_tasks);
                for id in outputs {
                    let task = tasks
                        .get_mut(&id)
                        .unwrap_or_else(|| panic!("Tool delivery has no task {id}"));
                    if task.delivery != RequestDelivery::Succeeded {
                        task.delivery = state;
                        task.last_delivery_request = Some(request);
                    }
                }
            }
            Self::TurnEnded { turn, status, .. } => {
                let target = session
                    .turns
                    .iter_mut()
                    .find(|item| item.id == turn)
                    .unwrap_or_else(|| panic!("End event has no turn {turn}"));
                Arc::make_mut(target).status = status;
            }
            Self::ReplyArtifactDefined { artifact } | Self::ReplyArtifactRevised { artifact } => {
                Arc::make_mut(&mut session.reply_artifacts).insert(artifact.id, artifact);
            }
            Self::ReplyArtifactStateSaved { version, state } => {
                Arc::make_mut(&mut session.reply_artifacts)
                    .get_mut(&version.artifact)
                    .unwrap_or_else(|| {
                        panic!(
                            "Missing reply artifact {} after validation",
                            version.artifact
                        )
                    })
                    .saved_state = Some(state);
            }
            Self::SliderDefined { artifact } | Self::SliderRevised { artifact } => {
                Arc::make_mut(&mut session.sliders).insert(artifact.id, artifact);
            }
            Self::SliderValueSaved { version, value } => {
                Arc::make_mut(&mut session.sliders)
                    .get_mut(&version.artifact)
                    .unwrap_or_else(|| {
                        panic!("Missing slider {} after validation", version.artifact)
                    })
                    .saved_value = Some(value);
            }
            Self::Name { name } => session.name = Some(name),
            Self::SubagentSelectionChanged { selection } => {
                session.selection.subagent = Some(selection);
            }
            Self::Archive { archived } => session.archived = archived,
        }
    }
}

fn last_turn(session: &mut Session) -> &mut Turn {
    Arc::make_mut(
        session
            .turns
            .last_mut()
            .unwrap_or_else(|| panic!("Execution event has no turn")),
    )
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn replay(
    file: &mut File,
    session: &mut Session,
    payloads: Option<&super::payload::PayloadFile>,
) -> io::Result<()> {
    file.seek(SeekFrom::Start(session.log_bytes))?;
    let mut reader = BufReader::new(file);
    let mut bytes = Vec::new();
    while let Some(entry) = read_entry(
        &mut reader,
        &mut bytes,
        session.id,
        session.log_bytes,
        payloads,
    )? {
        if !entry.changes(session)? {
            return Err(invalid(format!(
                "会话 {} 在日志位置 {} 出现重复记录",
                session.id, session.log_bytes
            )));
        }
        entry.apply(session);
        session.log_bytes += bytes.len() as u64;
    }
    Ok(())
}

fn read_entry(
    reader: &mut impl BufRead,
    bytes: &mut Vec<u8>,
    id: SessionId,
    offset: u64,
    payloads: Option<&super::payload::PayloadFile>,
) -> io::Result<Option<Entry>> {
    bytes.clear();
    reader.read_until(b'\n', bytes)?;
    if bytes.last() != Some(&b'\n') {
        return Ok(None);
    }
    match payloads {
        Some(file) => super::payload::decode(bytes, offset, file),
        None => serde_json::from_slice(bytes),
    }
    .map(Some)
    .map_err(|error| invalid(format!("会话 {id} 在日志位置 {offset} 的记录无效：{error}")))
}

impl SessionStore {
    pub(super) fn replay_context_suffix(
        &self,
        session: &Session,
        mut offset: u64,
        mut append: impl FnMut(ContextEvent<'_>),
    ) -> io::Result<()> {
        let end = session.log_bytes;
        if offset > end {
            return Err(invalid(format!("会话 {} 的检查点超出日志末尾", session.id)));
        }
        if offset == end {
            return Ok(());
        }
        let mut file = File::open(self.log_path(session.id))?;
        if offset > 0 {
            file.seek(SeekFrom::Start(offset - 1))?;
            let mut byte = [0];
            file.read_exact(&mut byte)?;
            if byte != *b"\n" {
                return Err(invalid(format!(
                    "会话 {} 的检查点未对齐日志记录",
                    session.id
                )));
            }
        }
        let mut reader = BufReader::new(file.take(end - offset));
        let mut bytes = Vec::new();
        while offset < end {
            let entry = read_entry(&mut reader, &mut bytes, session.id, offset, None)?.ok_or_else(
                || invalid(format!("会话 {} 的日志在 {offset} 提前结束", session.id)),
            )?;
            match entry {
                Entry::ProjectInstructionsInitialized { .. } => {
                    append(ContextEvent::ProjectInstructionsInitialized);
                }
                Entry::UserAccepted { message, .. } => {
                    append(ContextEvent::Message(&HistoryMessage::User(message)));
                }
                Entry::ResponseRecorded { reply, .. } => {
                    append(ContextEvent::Message(&HistoryMessage::Assistant(reply)));
                }
                Entry::CollaborationAccepted { input, .. } => {
                    append(ContextEvent::Message(&HistoryMessage::Collaboration(input)));
                }
                Entry::ToolOutputAppended { id, .. } => {
                    let output = session
                        .tool_outputs()
                        .iter()
                        .find(|output| output.id == id)
                        .ok_or_else(|| invalid(format!("未加载工具输出 {id}")))?;
                    append(ContextEvent::ToolOutput(output));
                }
                Entry::TurnEnded {
                    status: ReplyStatus::Stopped,
                    ..
                } => {
                    append(ContextEvent::TurnStopped);
                }
                _ => {}
            }
            offset += bytes.len() as u64;
        }
        Ok(())
    }

    pub(super) fn log_path(&self, id: SessionId) -> PathBuf {
        self.session_dir(id).join("session.jsonl")
    }

    pub(super) fn replay_log(&self, session: &mut Session) -> io::Result<()> {
        match File::open(self.log_path(session.id)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(mut file) => {
                let payloads = Arc::new(std::sync::Mutex::new(File::open(
                    self.log_path(session.id),
                )?));
                replay(&mut file, session, Some(&payloads))
            }
        }
    }

    pub(super) fn commit_entry(&self, session: &mut Session, entry: Entry) -> io::Result<()> {
        self.commit_record(session, entry, false)
    }

    pub(super) fn commit_record(
        &self,
        session: &mut Session,
        mut entry: Entry,
        append_output: bool,
    ) -> io::Result<()> {
        let started = std::time::Instant::now();
        removal::recover(self, session.id)?;
        let _base = self.base_for_write(session.id)?;
        let path = self.log_path(session.id);
        let mut open = OpenOptions::new();
        open.read(true).write(true).share_mode(FILE_SHARE_READ);
        let mut file = match open.open(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            result => Some(result?),
        };
        let len = match &file {
            Some(file) => file.metadata()?.len(),
            None => 0,
        };
        let open_us = started.elapsed().as_micros();
        if len < session.log_bytes {
            return Err(invalid(format!(
                "会话 {} 的日志短于缓存中的记录位置",
                session.id
            )));
        }
        let mut restored = None;
        if len > session.log_bytes {
            let mut latest = session.clone();
            let file = file
                .as_mut()
                .unwrap_or_else(|| panic!("Nonempty journal has no file handle"));
            replay(file, &mut latest, None)?;
            restored = Some(latest);
        }
        let current = restored.as_ref().unwrap_or(session);
        let changed = entry.changes(current)?;
        let publish = changed
            && match &entry {
                Entry::TurnStarted { .. } => current
                    .turns
                    .last()
                    .is_some_and(|turn| matches!(turn.status, ReplyStatus::Failed(_))),
                Entry::UserAccepted { .. }
                | Entry::Name { .. }
                | Entry::Archive { .. }
                | Entry::TurnEnded { .. } => true,
                _ => false,
            };
        let mut end = current.log_bytes;
        let mut write_us = 0;
        let sync_start;
        if changed {
            let mut bytes = serde_json::to_vec(&entry)?;
            bytes.push(b'\n');
            // Keep both journal lines replayable on their own, but share a single
            // durable write when the result can immediately enter model history.
            if append_output
                && let Entry::ToolResultSaved { origin, .. } = &entry
                && !current.tool_tasks().values().any(|task| {
                    task.result.is_some() && task.output_id.is_none() && task.conflict.is_none()
                })
            {
                let output = Entry::ToolOutputAppended {
                    origin: origin.clone(),
                    id: uuid::Uuid::new_v4(),
                };
                let mut staged = current.clone();
                entry.apply(&mut staged);
                staged.log_bytes = end + bytes.len() as u64;
                assert!(output.changes(&staged)?, "New tool output already exists");
                serde_json::to_writer(&mut bytes, &output)?;
                bytes.push(b'\n');
                restored = Some(staged);
                entry = output;
            }
            if file.is_none() {
                file = Some(open.create_new(true).open(path)?);
            }
            let writer = file
                .as_mut()
                .unwrap_or_else(|| panic!("Journal opened for append disappeared"));
            if len != end {
                writer.set_len(end)?;
            }
            let write_start = std::time::Instant::now();
            let written = writer
                .seek(SeekFrom::Start(end))
                .and_then(|_| writer.write_all(&bytes))
                .and_then(|()| writer.flush());
            write_us = write_start.elapsed().as_micros();
            sync_start = std::time::Instant::now();
            if let Err(error) = written.and_then(|()| writer.sync_all()) {
                writer
                    .set_len(end)
                    .and_then(|()| writer.sync_all())
                    .map_err(|rollback| {
                        io::Error::other(format!("{error}（回退未确认的日志记录失败：{rollback}）"))
                    })?;
                return Err(error);
            }
            end += bytes.len() as u64;
        } else {
            sync_start = std::time::Instant::now();
            if let Some(mut file) = file {
                file.flush()?;
                file.sync_all()?;
            }
        }
        let sync_us = sync_start.elapsed().as_micros();
        if let Some(restored) = restored {
            *session = restored;
        }
        if changed {
            entry.apply(session);
            session.log_bytes = end;
        }
        let journal_us = started.elapsed().as_micros();
        if publish {
            self.publish_summary(session);
        }
        const SLOW_COMMIT: std::time::Duration = std::time::Duration::from_millis(250);
        let elapsed = started.elapsed();
        if elapsed >= SLOW_COMMIT {
            tracing::debug!(session = %session.id, changed, open_us, write_us, sync_us, journal_us, publish, total_us = elapsed.as_micros(), "会话日志提交较慢");
        }
        Ok(())
    }
}
