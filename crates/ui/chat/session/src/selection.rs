use crate::cache::SessionCache;
use crate::{
    History, Records,
    view::{self, ChatDraft, DraftView, SessionView, SessionViews},
};
use agentelier_bridge_connection::{
    ArtifactId, ChatChannel, ChatFileScope, FileReference, FileReferenceError, MessageId,
    ProjectId, Session, SessionId, SessionPrepareError, SessionSummary, SessionTarget,
    SubmitChatError, TurnId, UserMessage,
};
use agentelier_ui_agent_host::{AgentHost, ModelDefaults, ModelSelection, SubagentSelection};
use agentelier_ui_chat_activity::{ChatActivity, Unread};
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use std::{path::PathBuf, sync::Arc, time::Instant};

#[derive(Resource, Default)]
pub struct Chat {
    state: ChatState,
    cache: SessionCache,
    loading: Option<SessionLoad>,
    next_request: u64,
    feedback: String,
    draft_feedback: Option<DraftFeedback>,
    session_open_revision: u64,
    status: Option<crate::StatusReport>,
}

struct SessionLoad {
    id: SessionId,
    work_log: Option<TurnId>,
    request: u64,
    started: Instant,
    task: Task<std::io::Result<Arc<Session>>>,
    latest: Option<Arc<Session>>,
}

struct DraftFeedback {
    draft: String,
    message: String,
}

pub enum ChatState {
    Preparing {
        project_id: Option<ProjectId>,
        directory: Option<PathBuf>,
        channel: ChatChannel,
        selection: Option<ModelSelection>,
    },
    Open(SessionId),
}

impl Default for ChatState {
    fn default() -> Self {
        Self::Preparing {
            project_id: None,
            directory: None,
            channel: ChatChannel::Codex,
            selection: None,
        }
    }
}

impl Chat {
    pub fn state(&self) -> &ChatState {
        &self.state
    }

    pub fn channel(&self) -> ChatChannel {
        match &self.state {
            ChatState::Preparing { channel, .. } => *channel,
            ChatState::Open(id) => self.selected(*id).channel,
        }
    }

    pub fn set_draft_channel(&mut self, next: ChatChannel) -> bool {
        let ChatState::Preparing {
            channel,
            selection: Some(selection),
            ..
        } = &mut self.state
        else {
            return false;
        };
        if !next.supports(selection) {
            return false;
        }
        if *channel != next {
            *channel = next;
            self.dismiss_status();
            tracing::info!(channel = ?next, "已选择本次聊天渠道");
        }
        true
    }

    pub fn set_draft_selection(&mut self, next: ModelSelection) -> bool {
        let ChatState::Preparing {
            selection, channel, ..
        } = &mut self.state
        else {
            return false;
        };
        if !channel.supports(&next) {
            return false;
        }
        *selection = Some(next);
        true
    }

    pub fn draft_directory_mut(&mut self) -> Option<&mut Option<PathBuf>> {
        match &mut self.state {
            ChatState::Preparing { directory, .. } => Some(directory),
            ChatState::Open(_) => None,
        }
    }

    pub fn clear_feedback(&mut self) {
        self.feedback.clear();
    }

    pub fn set_feedback(&mut self, text: String) {
        self.feedback = text;
    }

    pub fn clear_draft_feedback(&mut self) {
        self.draft_feedback = None;
    }

    pub fn set_draft_feedback(&mut self, draft: String, message: String) {
        self.draft_feedback = Some(DraftFeedback { draft, message });
    }

    #[cfg(feature = "brp")]
    pub fn cached_ids(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.cache.ids()
    }

    pub fn loading(&self) -> Option<SessionId> {
        self.loading.as_ref().map(|load| load.id)
    }

    fn open(&mut self, session: Arc<Session>) {
        self.loading = None;
        self.state = ChatState::Open(session.id);
        self.session_open_revision += 1;
        self.cache.opened(session);
        self.draft_feedback = None;
        self.status = None;
    }

    pub fn status(&self) -> Option<&crate::StatusReport> {
        self.status.as_ref()
    }

    pub fn dismiss_status(&mut self) {
        self.status = None;
    }

    pub(super) fn set_status(&mut self, report: crate::StatusReport) {
        self.status = Some(report);
    }

    pub fn session_open_revision(&self) -> u64 {
        self.session_open_revision
    }

    fn selected(&self, id: SessionId) -> &Session {
        self.cache
            .get(id)
            .unwrap_or_else(|| panic!("Missing selected session {id}"))
    }

    pub fn session(&self) -> Option<&Session> {
        match &self.state {
            ChatState::Preparing { .. } => None,
            ChatState::Open(id) => Some(self.selected(*id)),
        }
    }

    pub fn file_scope(&self) -> Option<ChatFileScope> {
        let (directory, project_id) = match &self.state {
            ChatState::Preparing {
                directory,
                project_id,
                ..
            } => (directory, *project_id),
            ChatState::Open(id) => {
                let session = self.selected(*id);
                (&session.directory, session.project_id)
            }
        };
        Some(ChatFileScope {
            directory: directory.as_ref()?.clone(),
            project_id,
        })
    }

    pub fn selection(&self) -> Option<&ModelSelection> {
        match &self.state {
            ChatState::Open(id) => Some(&self.selected(*id).selection),
            ChatState::Preparing { selection, .. } => selection.as_ref(),
        }
    }

    pub fn feedback(&self) -> &str {
        if let Some(restriction) = self.session().and_then(Session::send_restriction) {
            return restriction.message();
        }
        self.draft_feedback
            .as_ref()
            .map_or(&self.feedback, |error| &error.message)
    }

    pub fn has_draft_feedback(&self) -> bool {
        self.draft_feedback.is_some()
    }

    pub fn showing_draft_feedback(&self) -> bool {
        self.has_draft_feedback() && self.session().and_then(Session::send_restriction).is_none()
    }

    pub fn dismiss_edited_draft_feedback(&mut self, draft: &str) {
        if self
            .draft_feedback
            .as_ref()
            .is_some_and(|error| error.draft != draft)
        {
            self.draft_feedback = None;
        }
    }
}

pub(super) fn active_artifact_version(
    world: &World,
    session: SessionId,
    artifact: ArtifactId,
) -> Option<u32> {
    world
        .resource::<Chat>()
        .session()
        .filter(|visible| visible.id == session)
        .and_then(|visible| visible.reply_artifact(artifact))
        .map(|artifact| artifact.version)
}

fn navigation_composer(world: &mut World) -> Option<Entity> {
    let draft = *world.resource::<DraftView>();
    if (draft.picking)(world) || world.resource::<AgentHost>().is_closing() {
        return None;
    }
    (draft.editor)(world)
}

pub fn prepare(world: &mut World, project_id: Option<ProjectId>) -> bool {
    let Some(field) = navigation_composer(world) else {
        return false;
    };
    let directory = match project_id {
        Some(id) => {
            let Some(project) = crate::projects::get(world, id) else {
                return false;
            };
            project.default_directory.clone()
        }
        None => None,
    };
    show_draft(world, field, project_id, directory);
    true
}

fn show_draft(
    world: &mut World,
    field: Entity,
    project_id: Option<ProjectId>,
    directory: Option<PathBuf>,
) {
    world.resource_mut::<ChatActivity>().change_view();
    let defaults = world.resource::<ModelDefaults>().0.clone();
    remember_view(world, field);
    let mut chat = world.resource_mut::<Chat>();
    chat.loading = None;
    chat.session_open_revision += 1;
    chat.state = ChatState::Preparing {
        project_id,
        directory,
        channel: ChatChannel::Codex,
        selection: defaults,
    };
    chat.feedback.clear();
    chat.draft_feedback = None;
    chat.dismiss_status();
    view::restore(world, field, SessionView::default());
}

pub(crate) fn reset(world: &mut World) {
    let draft = *world.resource::<DraftView>();
    let field =
        (draft.editor)(world).unwrap_or_else(|| panic!("Missing composer while resetting chat"));
    show_draft(world, field, None, None);
}

fn remember_view(world: &mut World, field: Entity) {
    if let Some(id) = world.resource::<Chat>().session().map(|session| session.id) {
        crate::slider_values::flush(world, Some(id));
        crate::reply_artifact_states::flush(world, Some(id));
        SessionViews::save(world, id, field);
    }
}

pub(crate) fn restore_feedback(history: Res<History>, mut chat: ResMut<Chat>) {
    if let Some(error) = history.load_error() {
        chat.set_feedback(error.to_owned());
    }
}

pub(crate) fn set_default_selection(defaults: Res<ModelDefaults>, mut chat: ResMut<Chat>) {
    if chat.selection().is_none()
        && let Some(selection) = &defaults.0
    {
        chat.set_draft_selection(selection.clone());
    }
}

pub fn submit(
    world: &mut World,
    draft: ChatDraft,
    dispatch: impl FnOnce(
        &World,
        SessionTarget,
        UserMessage,
        &[FileReference],
    ) -> Result<(), SubmitChatError>,
) -> bool {
    submit_message(world, draft, None, dispatch)
}

pub fn submit_microphone(world: &mut World, wav: Arc<str>, seconds: f32) -> bool {
    let draft = ChatDraft {
        text: format!("语音消息 · {seconds:.1} 秒"),
        ..default()
    };
    submit_message(world, draft, Some(wav), |world, target, user, files| {
        world
            .resource::<agentelier_ui_agent_host::AgentHost>()
            .submit_chat(target, user, files)
    })
}

fn expand_stickers(
    text: &mut String,
    files: &mut [FileReference],
    images: &mut [agentelier_bridge_connection::UserScreenshot],
) {
    let mut places = images
        .iter_mut()
        .enumerate()
        .filter_map(|(index, image)| {
            let Some(agentelier_bridge_connection::StickerPlacement::Inline { byte }) =
                &mut image.sticker
            else {
                return None;
            };
            Some((byte, index))
        })
        .collect::<Vec<_>>();
    places.sort_by_key(|(byte, _)| **byte);
    let mut shift = 0;
    for (byte, index) in places {
        *byte += shift;
        let label = agentelier_bridge_connection::UserScreenshot::sticker_label(index);
        let space = crate::STICKER_SPACE;
        assert!(
            text[*byte..].starts_with(space),
            "Missing draft sticker at {byte}"
        );
        text.replace_range(*byte..*byte + space.len_utf8(), &label);
        let delta = label.len() - space.len_utf8();
        shift += delta;
        for file in files.iter_mut().filter(|file| file.range.start > *byte) {
            file.range.start += delta;
            file.range.end += delta;
        }
    }
}

fn submit_message(
    world: &mut World,
    mut draft: ChatDraft,
    microphone_wav: Option<Arc<str>>,
    dispatch: impl FnOnce(
        &World,
        SessionTarget,
        UserMessage,
        &[FileReference],
    ) -> Result<(), SubmitChatError>,
) -> bool {
    let submitted = Instant::now();
    let chat = world.resource::<Chat>();
    if chat.selection().is_none() || chat.session().and_then(Session::send_restriction).is_some() {
        return false;
    }
    let mut snapshots = match draft.attachments.into_snapshots() {
        Ok(snapshots) => snapshots,
        Err(reason) => {
            world
                .resource_mut::<Chat>()
                .set_draft_feedback(draft.text, reason);
            return false;
        }
    };
    if let Some(id) = chat
        .session()
        .filter(|session| session.project_instructions().is_none())
        .map(|session| session.id)
    {
        match world
            .resource::<Records>()
            .sessions()
            .initialize_project_instructions(id)
        {
            Ok(session) => refresh_cached(world.resource_mut::<Chat>(), Arc::new(session)),
            Err(reason) => {
                world.resource_mut::<Chat>().feedback = format!("无法接纳消息：{reason}");
                return false;
            }
        }
    }
    let chat = world.resource::<Chat>();
    let prepared = match &chat.state {
        ChatState::Preparing {
            project_id,
            directory,
            channel,
            selection,
        } => {
            match Session::prepare(
                *project_id,
                directory.clone(),
                *channel,
                selection
                    .clone()
                    .unwrap_or_else(|| panic!("Missing model selection")),
            ) {
                Ok(session) => Some(Arc::new(session)),
                Err(reason) => {
                    let mut chat = world.resource_mut::<Chat>();
                    if matches!(reason, SessionPrepareError::Directory { .. })
                        && let Some(file) = draft.files.first()
                    {
                        let error = FileReferenceError {
                            relative_path: file.relative_path.clone(),
                            reason: reason.to_string(),
                        };
                        chat.draft_feedback = Some(DraftFeedback {
                            draft: draft.text,
                            message: error.to_string(),
                        });
                    } else {
                        chat.feedback = format!("无法接纳消息：{reason}");
                    }
                    return false;
                }
            }
        }
        ChatState::Open(_) => None,
    };
    let target = match &prepared {
        Some(session) => SessionTarget::New(Arc::clone(session)),
        None => SessionTarget::Existing(
            chat.session()
                .unwrap_or_else(|| panic!("Missing open session"))
                .id,
        ),
    };
    let id = prepared
        .as_deref()
        .or_else(|| chat.session())
        .unwrap_or_else(|| panic!("Missing submitted session"))
        .id;
    let mut text = draft.text.clone();
    expand_stickers(&mut text, &mut draft.files, &mut snapshots.screenshots);
    let user = UserMessage {
        microphone_wav,
        id: MessageId::new_v4(),
        text: if text.trim().is_empty() {
            String::new()
        } else {
            text
        },
        screenshots: snapshots.screenshots,
        documents: snapshots.documents,
        audios: snapshots.audios,
    };
    if let Err(reason) = dispatch(world, target, user.clone(), &draft.files) {
        let mut chat = world.resource_mut::<Chat>();
        match reason {
            SubmitChatError::SkillReference(error) => {
                tracing::info!(session = %id, skill = %error.name, "消息中的 Skill 引用未通过校验");
                chat.draft_feedback = Some(DraftFeedback {
                    draft: draft.text,
                    message: error.to_string(),
                });
            }
            SubmitChatError::FileReference(error) => {
                tracing::info!(session = %id, path = %error.relative_path, reason = %error.reason, "消息中的文件引用未通过校验");
                chat.draft_feedback = Some(DraftFeedback {
                    draft: draft.text,
                    message: error.to_string(),
                });
            }
            SubmitChatError::Worker(reason) => {
                tracing::error!(session = %id, error = %reason, "无法提交聊天消息");
                chat.draft_feedback = None;
                chat.feedback = format!("无法接纳消息：{reason}");
            }
        }
        return false;
    }
    world.resource_mut::<Chat>().loading = None;
    tracing::debug!(session = %id, message_id = %user.id,
        submit_us = submitted.elapsed().as_micros(), "界面已提交聊天消息");
    if !world.resource::<ChatActivity>().contains(id) {
        (world.resource::<view::ReadingView>().restore)(world, view::ReadingPosition::Bottom);
    }
    world.resource_mut::<ChatActivity>().submit(id, user);
    if let Some(session) = prepared {
        world.resource_mut::<Chat>().open(session);
    }
    let mut chat = world.resource_mut::<Chat>();
    chat.feedback.clear();
    chat.draft_feedback = None;
    true
}

pub fn open(world: &mut World, id: SessionId) -> bool {
    open_at(world, id, None)
}

pub fn open_work_log(world: &mut World, id: SessionId, turn: TurnId) -> bool {
    open_at(world, id, Some(turn))
}

fn open_at(world: &mut World, id: SessionId, work_log: Option<TurnId>) -> bool {
    let Some(field) = navigation_composer(world) else {
        return false;
    };
    let started = Instant::now();
    let mut chat = world.resource_mut::<Chat>();
    if let Some(load) = chat
        .bypass_change_detection()
        .loading
        .as_mut()
        .filter(|load| load.id == id)
    {
        let changed = load.work_log != work_log;
        load.work_log = work_log;
        return changed;
    }
    chat.bypass_change_detection().loading = None;
    if chat.session().is_some_and(|session| session.id == id) {
        if let Some(turn) = work_log {
            (world.resource::<view::ReadingView>().restore)(
                world,
                view::ReadingPosition::WorkLog(turn),
            );
            return true;
        }
        return false;
    }
    if let Some(session) = chat.cache.get(id).cloned() {
        return show_session(world, field, session, started, true, work_log);
    }
    let store = Arc::clone(world.resource::<Records>().sessions());
    let mut chat = world.resource_mut::<Chat>();
    let state = chat.bypass_change_detection();
    state.next_request += 1;
    let request = state.next_request;
    tracing::debug!(session=%id, request,"开始后台读取会话");
    let task = IoTaskPool::get().spawn(async move {
        let result = store.load(id).map(Arc::new);
        tracing::debug!(session=%id, request, read_us=started.elapsed().as_micros(), "会话读取任务结束");
        result
    });
    state.loading = Some(SessionLoad {
        id,
        work_log,
        request,
        started,
        task,
        latest: None,
    });
    world.write_message(RequestRedraw);
    true
}

pub(super) fn poll_open(world: &mut World) {
    let mut chat = world.resource_mut::<Chat>();
    let Some(load) = chat.bypass_change_detection().loading.as_mut() else {
        return;
    };
    let Some(result) = check_ready(&mut load.task) else {
        world.write_message(RequestRedraw);
        return;
    };
    let SessionLoad {
        id,
        work_log,
        request,
        started,
        latest,
        ..
    } = chat
        .bypass_change_detection()
        .loading
        .take()
        .unwrap_or_else(|| panic!("Missing pending session load"));
    let Some(field) = navigation_composer(world) else {
        return;
    };
    let session = match result {
        Ok(loaded) => latest
            .filter(|s| s.is_at_least_as_recent_as(&loaded))
            .unwrap_or(loaded),
        Err(error) => {
            tracing::error!(session=%id, request, %error, "无法读取会话");
            world.resource_mut::<Chat>().feedback = format!("无法打开会话 {id}：{error}");
            return;
        }
    };
    assert_eq!(session.id, id, "Session load returned the wrong session");
    show_session(world, field, session, started, false, work_log);
}

fn show_session(
    world: &mut World,
    field: Entity,
    mut session: Arc<Session>,
    started: Instant,
    cached: bool,
    work_log: Option<TurnId>,
) -> bool {
    let id = session.id;
    if session.archived {
        return false;
    }
    world.resource_mut::<ChatActivity>().change_view();
    remember_view(world, field);
    if let Some(cached) = world.resource::<Chat>().cache.get(id)
        && cached.is_at_least_as_recent_as(&session)
    {
        session = Arc::clone(cached);
    }
    restore_results(world, &mut session);
    let mut view = world.resource_mut::<SessionViews>().take(id);
    if let Some(turn) = work_log {
        view.position = view::ReadingPosition::WorkLog(turn);
    }
    let mut chat = world.resource_mut::<Chat>();
    chat.open(session);
    chat.feedback.clear();
    world.resource_mut::<Unread>().clear(id);
    view::restore(world, field, view);
    tracing::debug!(session=%id,cached,open_us=started.elapsed().as_micros(),"已切换会话视图");
    true
}

fn restore_results(world: &World, session: &mut Arc<Session>) {
    let id = session.id;
    if world.resource::<ChatActivity>().contains(id) {
        return;
    }
    if session
        .turns
        .iter()
        .any(|turn| turn.status == agentelier_bridge_connection::ReplyStatus::Pending)
    {
        world
            .resource::<Records>()
            .sessions()
            .interrupt_pending(Arc::make_mut(session), None);
    }
}

pub(crate) fn forget(world: &mut World, id: SessionId) {
    let mut chat = world.resource_mut::<Chat>();
    if chat.loading.as_ref().is_some_and(|load| load.id == id) {
        chat.loading = None;
    }
    chat.cache.remove(id);
    world.resource_mut::<History>().remove(id);
    world.resource_mut::<SessionViews>().take(id);
    world.resource_mut::<Unread>().clear(id);
}

pub fn rename(world: &mut World, id: SessionId, name: &str) -> std::io::Result<()> {
    let session = match world.resource::<Records>().sessions().rename(id, name) {
        Ok(session) => session,
        Err(reason) => {
            world.resource_mut::<Chat>().feedback = format!("无法保存会话名称：{reason}");
            return Err(reason);
        }
    };
    tracing::info!(session = %id, "已保存会话名称");
    world.resource_mut::<Chat>().feedback.clear();
    record_saved(world, session);
    Ok(())
}

pub fn set_subagent_selection(
    world: &mut World,
    id: SessionId,
    selection: SubagentSelection,
) -> std::io::Result<()> {
    let session = match world
        .resource::<Records>()
        .sessions()
        .set_subagent_selection(id, selection)
    {
        Ok(session) => session,
        Err(reason) => {
            tracing::error!(session = %id, %reason, "无法保存子 Agent 设置");
            world
                .resource_mut::<Chat>()
                .set_feedback(format!("无法保存子 Agent 设置：{reason}"));
            return Err(reason);
        }
    };
    tracing::info!(session = %id, subagent = ?session.selection.subagent, "已保存子 Agent 设置");
    world.resource_mut::<Chat>().clear_feedback();
    record_saved(world, session);
    Ok(())
}

pub fn record_saved(world: &mut World, session: Session) {
    record_snapshot(world, Arc::new(session));
}

pub fn record_snapshot(world: &mut World, session: Arc<Session>) {
    if world
        .resource::<Chat>()
        .cache
        .get(session.id)
        .is_some_and(|cached| !session.is_at_least_as_recent_as(cached))
    {
        return;
    }
    let summary = SessionSummary::from(session.as_ref());
    if !world.resource::<History>().entries().contains(&summary) {
        world.resource_mut::<History>().record(summary);
    }
    refresh_cached(world.resource_mut::<Chat>(), session);
}

pub(crate) fn refresh_cached(mut chat: Mut<Chat>, session: Arc<Session>) {
    if chat
        .cache
        .get(session.id)
        .is_some_and(|cached| !session.is_at_least_as_recent_as(cached))
    {
        return;
    }
    if let Some(load) = &mut chat.bypass_change_detection().loading
        && load.id == session.id
        && load
            .latest
            .as_ref()
            .is_none_or(|old| session.is_at_least_as_recent_as(old))
    {
        load.latest = Some(Arc::clone(&session));
    }
    let selected = matches!(chat.state, ChatState::Open(id) if id == session.id);
    if let Some(cached) = chat.bypass_change_detection().cache.get_mut(session.id) {
        *cached = session;
        if selected {
            chat.set_changed();
        }
    }
}

pub fn archive(world: &mut World, id: SessionId) -> bool {
    if crate::editor_open(world) {
        return false;
    }
    let Some(field) = navigation_composer(world) else {
        return false;
    };
    if !world
        .resource::<History>()
        .entries()
        .iter()
        .any(|entry| entry.id == id && !entry.archived)
    {
        return false;
    }
    if world.resource::<ChatActivity>().contains(id) {
        tracing::info!(session = %id, "会话仍在回复，暂不能归档");
        world.resource_mut::<Chat>().feedback = "请先停止该会话的回复，再归档。".into();
        return false;
    }
    let result = world
        .resource::<Records>()
        .sessions()
        .set_archived(id, true);
    match result {
        Ok(session) => {
            record_saved(world, session);
            if world
                .resource::<Chat>()
                .session()
                .is_some_and(|session| session.id == id)
            {
                show_draft(world, field, None, None);
            } else if !world.resource::<Chat>().feedback.is_empty() {
                world.resource_mut::<Chat>().feedback.clear();
            }
            tracing::info!(session = %id, "已归档会话");
            true
        }
        Err(reason) => {
            tracing::error!(session = %id, error = %reason, "归档会话失败");
            world.resource_mut::<Chat>().feedback = format!("无法归档会话 {id}：{reason}");
            false
        }
    }
}
