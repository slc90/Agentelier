use crate::CodexUsageCache;
use agentelier_bridge_connection::{
    AccountState, ChatFileQuery, ChatFileScope, Connection, ConnectionEvent, DeliveryError,
    FileReference, McpCatalog, MemoryWiki, Model, ProjectStore, SessionId, SessionStore,
    SessionTarget, SkillCatalog, SubmitChatError, SubmitError, UserMessage, WakeFailed,
};
use agentelier_ui_config::{AppConfig, ConfigFile, ConfirmedLoginDirectory};
use agentelier_ui_runtime::diagnostics;
use bevy::{
    prelude::*,
    window::RequestRedraw,
    winit::{EventLoopProxyWrapper, WinitUserEvent},
};
use bevy_widgetry::job::{
    JobManager, JobManagerPlugin, ShutdownHandle, ShutdownMessage, ShutdownPhase,
};
use std::{io, path::PathBuf, sync::Arc, time::Duration};
use tracing::{debug, error, info, warn};

const RESULTS_PER_UPDATE: usize = 32;
const JOB_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

pub struct AgentHostPlugin {
    gpt_space: PathBuf,
    store: Arc<SessionStore>,
    projects: Arc<ProjectStore>,
}

impl AgentHostPlugin {
    pub fn new(gpt_space: PathBuf, store: Arc<SessionStore>, projects: Arc<ProjectStore>) -> Self {
        Self {
            gpt_space,
            store,
            projects,
        }
    }
}

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgentHostSystems;

#[derive(Message)]
pub struct AgentMessage(pub ConnectionEvent);

#[derive(Message)]
pub struct ImageEditQueued {
    pub session: SessionId,
    pub user: UserMessage,
}

#[derive(Resource, Default)]
pub enum ModelDirectory {
    #[default]
    WaitingForAccount,
    Loading,
    Ready(Vec<Model>),
    Failed(String),
}

#[derive(Message, Debug, Clone, Copy)]
pub enum AppShutdownRequested {
    SystemTray,
    #[cfg(feature = "brp")]
    Brp,
}

#[derive(Resource, Default)]
pub struct OpenAiApiSaveError(pub Option<String>);

#[derive(Resource)]
pub struct AgentHost {
    store: Arc<SessionStore>,
    connection: Option<Connection>,
    lifecycle: Lifecycle,
}

enum Lifecycle {
    Running,
    Closing { jobs: Option<ShutdownHandle> },
    Finished,
}

impl Plugin for AgentHostPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<JobManagerPlugin>() {
            app.add_plugins(JobManagerPlugin);
        }
        #[cfg(feature = "brp")]
        crate::brp::install(app);
        let proxy = (**app.world().resource::<EventLoopProxyWrapper>()).clone();
        let connection = Connection::start(
            &self.gpt_space,
            Arc::clone(&self.store),
            Arc::clone(&self.projects),
            move || {
                proxy
                    .send_event(WinitUserEvent::WakeUp)
                    .map_err(|_| WakeFailed)
            },
        )
        .unwrap_or_else(|error| panic!("Could not start Agent connection: {error}"));
        let config = app.world().resource::<AppConfig>();
        let directory = config.login_directory().map(ToOwned::to_owned);
        connection.update_api_config(config.openai_api_enabled(), directory.clone());
        connection
            .restore(directory)
            .unwrap_or_else(|error| panic!("Could not submit Agent startup restore: {error}"));
        debug!("已提交 Agent 启动恢复");
        app.insert_resource(AgentHost {
            store: Arc::clone(&self.store),
            connection: Some(connection),
            lifecycle: Lifecycle::Running,
        })
        .init_resource::<ModelDirectory>()
        .init_resource::<CodexUsageCache>()
        .init_resource::<OpenAiApiSaveError>()
        .init_resource::<crate::ModelDefaults>()
        .init_resource::<crate::world::revisions::ReplyArtifactRevisions>()
        .add_message::<AgentMessage>()
        .add_message::<ImageEditQueued>()
        .add_message::<AppShutdownRequested>()
        .add_systems(
            Update,
            (
                begin_shutdown,
                receive,
                crate::world::revisions::finish,
                crate::model_defaults::initialize,
            )
                .chain()
                .in_set(AgentHostSystems),
        )
        .add_systems(PostUpdate, finish_shutdown);
    }
}

impl AgentHost {
    pub(crate) fn session_store(&self) -> &Arc<SessionStore> {
        &self.store
    }

    #[cfg(feature = "brp")]
    pub(crate) fn brp_lifecycle(&self) -> &'static str {
        match self.lifecycle {
            Lifecycle::Running => "running",
            Lifecycle::Closing { .. } => "closing",
            Lifecycle::Finished => "finished",
        }
    }

    pub fn is_closing(&self) -> bool {
        matches!(
            self.lifecycle,
            Lifecycle::Closing { .. } | Lifecycle::Finished
        )
    }

    pub fn mcp_catalog(&self) -> Result<Arc<McpCatalog>, String> {
        self.running_connection()
            .map_err(|error| error.to_string())?
            .mcp_catalog()
    }

    pub fn skill_catalog(&self) -> io::Result<SkillCatalog> {
        self.running_connection()?.skill_catalog()
    }

    pub fn active_memory(&self) -> io::Result<MemoryWiki> {
        Ok(self.running_connection()?.active_memory())
    }

    pub fn skills_revision(&self) -> Option<u64> {
        self.running_connection()
            .ok()
            .map(Connection::skills_revision)
    }

    pub(crate) fn running_connection(&self) -> io::Result<&Connection> {
        matches!(self.lifecycle, Lifecycle::Running)
            .then(|| self.connection())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "Agent 后台当前不可用"))
    }

    pub fn submit_image_edit(
        world: &mut World,
        request: agentelier_bridge_connection::ImageEditRequest,
    ) -> Result<agentelier_bridge_connection::MessageId, String> {
        let session = request.source.session;
        let user = world
            .resource::<Self>()
            .running_connection()
            .map_err(|error| error.to_string())?
            .submit_image_edit(request)?;
        let id = user.id;
        world.write_message(ImageEditQueued { session, user });
        Ok(id)
    }

    pub fn image_edit_status(
        &self,
        id: agentelier_bridge_connection::MessageId,
    ) -> Option<agentelier_bridge_connection::ImageEditStatus> {
        self.running_connection().ok()?.image_edit_status(id)
    }

    pub fn sync_api_config(&self, config: &AppConfig) {
        self.connection().update_api_config(
            config.openai_api_enabled(),
            config.login_directory().map(ToOwned::to_owned),
        );
    }

    pub fn save_openai_api_enabled(
        &self,
        config: &mut AppConfig,
        file: &ConfigFile,
        feedback: &mut OpenAiApiSaveError,
        enabled: bool,
    ) -> io::Result<bool> {
        let result = config.save_openai_api_enabled(file, enabled);
        match &result {
            Ok(changed) => {
                if *changed || self.connection().api_config().enabled != enabled {
                    self.sync_api_config(config);
                }
                feedback.0 = None;
            }
            Err(error) => {
                feedback.0 = Some(format!("无法保存 OpenAI API 设置：{error}"));
                error!(enabled, %error, "保存 OpenAI API 设置失败");
            }
        }
        result
    }

    pub fn login(&self, directory: ConfirmedLoginDirectory) -> Result<u64, SubmitError> {
        if !matches!(self.lifecycle, Lifecycle::Running) {
            return Err(SubmitError::Closed);
        }
        self.connection().login(directory.into_path())
    }

    pub fn cancel_login(&self, operation_id: u64) -> bool {
        matches!(self.lifecycle, Lifecycle::Running) && self.connection().cancel_login(operation_id)
    }

    pub fn query_chat_files(&self, scope: ChatFileScope) -> Result<ChatFileQuery, SubmitError> {
        if !matches!(self.lifecycle, Lifecycle::Running) {
            return Err(SubmitError::Closed);
        }
        self.connection().query_chat_files(scope)
    }

    pub(crate) fn load_codex_usage(&self) -> Result<u64, SubmitError> {
        if self.is_closing() {
            return Err(SubmitError::Closed);
        }
        self.connection().load_codex_usage()
    }

    pub fn submit_chat(
        &self,
        target: SessionTarget,
        user: UserMessage,
        files: &[FileReference],
    ) -> Result<(), SubmitChatError> {
        if !matches!(self.lifecycle, Lifecycle::Running) {
            return Err(SubmitChatError::Worker(SubmitError::Closed));
        }
        self.connection().submit_chat(target, user, files)
    }

    #[cfg(feature = "brp")]
    pub fn submit_compacting_chat(
        &self,
        target: SessionTarget,
        user: UserMessage,
        files: &[FileReference],
    ) -> Result<(), SubmitChatError> {
        if !matches!(self.lifecycle, Lifecycle::Running) {
            return Err(SubmitChatError::Worker(SubmitError::Closed));
        }
        self.connection()
            .submit_compacting_chat(target, user, files)
    }

    pub fn stop_reply(&self, id: SessionId) -> bool {
        matches!(self.lifecycle, Lifecycle::Running) && self.connection().stop_reply(id)
    }

    pub fn busy_sessions(&self) -> std::collections::HashSet<SessionId> {
        self.connection
            .as_ref()
            .map_or_else(Default::default, Connection::busy_sessions)
    }

    pub fn check_session_delete(&self, store: &SessionStore, id: SessionId) -> std::io::Result<()> {
        if let Some(connection) = &self.connection {
            connection.check_session_delete(store, id)
        } else {
            store.check_delete(id)
        }
    }

    pub fn delete_session(&self, store: &SessionStore, id: SessionId) -> std::io::Result<()> {
        if let Some(connection) = &self.connection {
            connection.delete_session(store, id)
        } else {
            store.delete(id)
        }
    }

    pub fn session_context(
        &self,
        id: SessionId,
    ) -> std::io::Result<Option<agentelier_bridge_connection::ContextStatus>> {
        match &self.connection {
            Some(connection) => connection.session_context(&self.store, id),
            None => Ok(None),
        }
    }

    pub fn name_session(
        &self,
        session_id: SessionId,
        channel: agentelier_bridge_connection::ChatChannel,
        model: String,
        first_message: String,
    ) -> Result<u64, SubmitError> {
        if !matches!(self.lifecycle, Lifecycle::Running) {
            return Err(SubmitError::Closed);
        }
        self.connection()
            .name_session(session_id, channel, model, first_message)
    }

    fn connection(&self) -> &Connection {
        self.connection
            .as_ref()
            .unwrap_or_else(|| panic!("Running AgentHost lost its connection"))
    }

    fn drain_batch(
        &self,
        mut publish: impl FnMut(ConnectionEvent),
        wake: impl FnOnce(),
    ) -> Result<(), DeliveryError> {
        let Some(connection) = &self.connection else {
            return Ok(());
        };
        if let Some(reason) = connection.take_delivery_error() {
            error!(%reason, "Agent 结果交付失败");
        }
        for _ in 0..RESULTS_PER_UPDATE {
            let Some(result) = connection.try_receive()? else {
                return Ok(());
            };
            publish(result);
        }
        wake();
        Ok(())
    }
}

fn receive(
    host: Res<AgentHost>,
    mut directory: ResMut<ModelDirectory>,
    mut usage: ResMut<CodexUsageCache>,
    proxy: Res<EventLoopProxyWrapper>,
    mut messages: MessageWriter<AgentMessage>,
    mut commands: Commands,
) -> Result {
    let mut wake_failed = false;
    host.drain_batch(
        |event| {
            let event = match event {
                ConnectionEvent::OpenAiCreditsExhausted { version } => {
                    commands.queue(move |world: &mut World| {
                        persist_automatic_api_shutdown(world, version)
                    });
                    return;
                }
                ConnectionEvent::WorldRequested(request) => {
                    commands.queue(move |world: &mut World| crate::world::receive(request, world));
                    return;
                }
                event => event,
            };
            match &event {
                ConnectionEvent::Restored(account) | ConnectionEvent::AccountChanged(account) => {
                    usage.account_changed(account, &host);
                    if matches!(account, AccountState::SignedIn(_))
                        && matches!(*directory, ModelDirectory::WaitingForAccount)
                        && !host.is_closing()
                    {
                        *directory = ModelDirectory::Loading;
                        debug!("开始读取本次运行的模型目录");
                        if let Err(error) = host.connection().load_models() {
                            *directory = ModelDirectory::Failed(error.to_string());
                        }
                    }
                }
                ConnectionEvent::CodexUsageLoaded {
                    operation_id,
                    result,
                } => {
                    usage.complete(*operation_id, result.as_ref().ok().copied());
                }
                ConnectionEvent::ModelsLoaded(Ok(models)) => {
                    *directory = ModelDirectory::Ready(models.clone());
                }
                ConnectionEvent::ModelsLoaded(Err(error)) => {
                    warn!(%error, "读取模型目录失败");
                    *directory = ModelDirectory::Failed(error.clone());
                }
                _ => (),
            }
            if matches!(&event, ConnectionEvent::Restored(_)) {
                debug!("已向应用发布 Agent 启动恢复结果");
            }
            messages.write(AgentMessage(event));
        },
        || {
            wake_failed = proxy.send_event(WinitUserEvent::WakeUp).is_err();
        },
    )
    .map_err(diagnostics::operation)?;
    if wake_failed {
        return Err(diagnostics::operation(DeliveryError::WakeFailed));
    }
    Ok(())
}

fn persist_automatic_api_shutdown(world: &mut World, version: u64) {
    let Some(connection) = world.resource::<AgentHost>().connection.as_ref() else {
        return;
    };
    let current = connection.api_config();
    if current.version != version || current.enabled {
        return;
    }
    let result = world.resource_scope(|world, mut config: Mut<AppConfig>| {
        config.persist_openai_api_disabled(world.resource::<ConfigFile>())
    });
    let mut feedback = world.resource_mut::<OpenAiApiSaveError>();
    feedback.0 = match result {
        Ok(()) => {
            info!(version, "OpenAI API 已因文生图额度耗尽而关闭");
            None
        }
        Err(error) => {
            error!(version, %error, "OpenAI API 已关闭，但保存配置失败");
            Some(format!("OpenAI API 已关闭，无法保存设置：{error}"))
        }
    };
}

fn begin_shutdown(mut host: ResMut<AgentHost>, mut requests: MessageReader<AppShutdownRequested>) {
    let source = requests.read().next().copied();
    requests.clear();
    if let Some(source) = source
        && matches!(host.lifecycle, Lifecycle::Running)
    {
        host.connection().begin_close();
        host.lifecycle = Lifecycle::Closing { jobs: None };
        info!(?source, "已请求退出应用，正在等待后台收尾");
    }
}

fn finish_shutdown(
    mut host: ResMut<AgentHost>,
    manager: Res<JobManager>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut exit: MessageWriter<AppExit>,
) {
    let Lifecycle::Closing { jobs } = &mut host.lifecycle else {
        return;
    };
    // Give UI systems in Update time to cancel dialogs before the manager rejects new jobs.
    let jobs = jobs.get_or_insert_with(|| {
        manager
            .begin_shutdown(JOB_SHUTDOWN_TIMEOUT)
            .unwrap_or_else(|failure| panic!("Could not start Widgetry job shutdown: {failure}"))
    });
    while let Some(message) = jobs.try_recv() {
        if let ShutdownMessage::TimedOut { remaining } = message {
            warn!(remaining = ?remaining, "界面后台任务收尾超时，继续等待回收");
        }
    }
    if jobs.status().phase != ShutdownPhase::Finished
        || host
            .connection
            .as_ref()
            .is_some_and(|connection| !connection.is_finished())
    {
        redraw.write(RequestRedraw);
        return;
    }
    let result = host.connection.take().map_or(Ok(()), Connection::join);
    host.lifecycle = Lifecycle::Finished;
    match result {
        Ok(()) => {
            debug!("Agent 和界面后台任务已回收，退出应用");
            exit.write(AppExit::Success);
        }
        Err(error) => {
            error!(%error, "应用退出时未能确认后台收尾");
            exit.write(AppExit::error());
        }
    }
}
