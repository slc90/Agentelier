mod reaction;

use super::{SessionId, Shared};
use agentelier_agent_account::AccountBinding;
use agentelier_agent_codex_client::RequestSource;
use agentelier_agent_companion::{Feed, Inbox, identifier};
use reaction::{Job, Outcome, Trigger};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

const POLL: Duration = Duration::from_millis(400);
const MAX_SOURCES: usize = 4;
const DEFAULT_MINUTES: u64 = 60;
pub(crate) const MAX_MINUTES: u64 = 240;
const RECENT_LIMIT: usize = 16;
const MODEL_INTERVAL: Duration = Duration::from_secs(45);
const NOTICE_INTERVAL: Duration = Duration::from_secs(10);
pub(crate) const MAX_NOTICES: usize = 8;
const MAX_DECISIONS: u32 = 60;
const MAX_FAILURES: u32 = 3;

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    #[default]
    Listen,
    Notify,
    Voice,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Notice {
    kind: String,
    text: String,
    #[serde(default, deserialize_with = "agentelier_agent_companion::string_tag")]
    emotion: crate::VoiceEmotion,
}

enum Policy {
    Listen,
    Notify(BTreeMap<String, Notice>),
    Voice,
}

impl Policy {
    fn new(mode: Mode, notices: Option<Vec<Notice>>) -> Result<Self, String> {
        match (mode, notices) {
            (Mode::Listen, None) => Ok(Self::Listen),
            (Mode::Voice, None) => Ok(Self::Voice),
            (Mode::Notify, Some(items)) if (1..=MAX_NOTICES).contains(&items.len()) => {
                let mut templates = BTreeMap::new();
                for notice in items {
                    if !identifier(&notice.kind)
                        || !crate::tools::valid_companion_wording(&notice.text)
                    {
                        return Err("通知类型或固定播报文案无效。".into());
                    }
                    if templates.insert(notice.kind.clone(), notice).is_some() {
                        return Err("同一事件类型只能指定一条通知。".into());
                    }
                }
                Ok(Self::Notify(templates))
            }
            (Mode::Notify, _) => Err(format!("notify 需要 1 至 {MAX_NOTICES} 条固定通知。")),
            (_, Some(_)) => Err("只有 notify 可以指定 notices。".into()),
        }
    }

    fn mode(&self) -> Mode {
        match self {
            Self::Listen => Mode::Listen,
            Self::Notify(_) => Mode::Notify,
            Self::Voice => Mode::Voice,
        }
    }

    fn ready(&self, feed: &Feed) -> bool {
        match self {
            Self::Listen => false,
            Self::Notify(_) => feed.local_ready(),
            Self::Voice => feed.ready(),
        }
    }

    fn take(&self, feed: &mut Feed) -> Option<(Trigger, Duration)> {
        match self {
            Self::Listen => None,
            Self::Notify(notices) => {
                let signal = feed.take_local(|kind| notices.contains_key(kind))?;
                let notice = &notices[&signal.kind];
                let trigger = Trigger::Local {
                    text: notice.text.clone(),
                    emotion: notice.emotion,
                };
                Some((trigger, NOTICE_INTERVAL))
            }
            Self::Voice => Some((Trigger::Model(feed.take_ready()?), MODEL_INTERVAL)),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Start {
        source: String,
        #[serde(default, deserialize_with = "agentelier_agent_companion::string_tag")]
        mode: Mode,
        notices: Option<Vec<Notice>>,
        minutes: Option<u64>,
    },
    Status {
        source: Option<String>,
    },
    Recent {
        source: String,
    },
    Stop {
        source: Option<String>,
    },
}

pub(crate) enum Command {
    Control {
        owner: SessionId,
        requester: RequestSource,
        action: Action,
        cancelled: CancellationToken,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    Interrupt,
    Forget(SessionId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    session: SessionId,
    binding: Option<AccountBinding>,
}

impl Owner {
    fn authorized(self, shared: &Shared) -> bool {
        !shared.shutdown.is_cancelled()
            && self
                .binding
                .is_none_or(|binding| shared.account.matches_binding(binding))
    }

    fn current(self, shared: &Shared) -> bool {
        self.authorized(shared) && matches!(shared.store.is_archived(self.session), Ok(false))
    }
}

struct Subscription {
    owner: Owner,
    policy: Policy,
    until: Instant,
    inbox: Inbox,
    feed: Feed,
    lifetime: CancellationToken,
    next: Instant,
    decisions: u32,
    failures: u32,
    last_error: Option<&'static str>,
    last_spoken: Option<String>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

impl Subscription {
    fn status(&self, source: &str) -> Value {
        json!({
            "source":source, "mode":self.policy.mode(),
            "seconds_left": self.until.saturating_duration_since(Instant::now()).as_secs(),
            "received":self.feed.received(), "decisions":self.decisions,
            "last_spoken":self.last_spoken, "last_error":self.last_error,
            "voice_paused":self.paused(),
        })
    }

    fn paused(&self) -> bool {
        self.failures >= MAX_FAILURES
            || (self.policy.mode() == Mode::Voice && self.decisions >= MAX_DECISIONS)
    }

    fn poll(&mut self, shared: &Shared, source: &str) -> bool {
        if self.until <= Instant::now() || !self.owner.authorized(shared) {
            tracing::info!(source, "陪伴时长已到或会话授权已失效，停止订阅");
            return false;
        }
        match self.inbox.poll() {
            Ok(events) => {
                self.feed.receive(events);
                true
            }
            Err(error) => {
                tracing::warn!(source, kind = ?error.kind(), "陪伴收件失败，停止订阅");
                false
            }
        }
    }
}

#[derive(Default)]
struct Listeners(BTreeMap<String, Subscription>);

impl Listeners {
    fn stop(&mut self, session: SessionId, name: Option<&str>) -> usize {
        let before = self.0.len();
        self.0.retain(|source, sub| {
            sub.owner.session != session || name.is_some_and(|selected| source != selected)
        });
        let count = before - self.0.len();
        if count != 0 {
            tracing::info!(count, "已停止会话的陪伴订阅");
        }
        count
    }

    fn start(
        &mut self,
        shared: &Shared,
        owner: Owner,
        source: String,
        policy: Policy,
        minutes: u64,
    ) -> Result<Value, String> {
        if !(1..=MAX_MINUTES).contains(&minutes) {
            return Err(format!("订阅时长应为 1 至 {MAX_MINUTES} 分钟。"));
        }
        if policy.mode() != Mode::Listen && shared.tools.voice.is_none() {
            return Err("语音未启用，可改用 listen 仅在本地收件。".into());
        }
        if policy.mode() == Mode::Voice && owner.binding.is_none() {
            return Err("后台模型决策需要 Codex 会话，可改用 listen。".into());
        }
        if let Some(sub) = self.0.get(&source) {
            if sub.owner != owner {
                return Err("该事件源已被占用。".into());
            }
            // Never forward events collected under an earlier listen-only grant.
            self.0.remove(&source);
        } else if self.0.len() >= MAX_SOURCES {
            return Err("同时监听的事件源已达上限。".into());
        }
        let inbox = Inbox::open(&source).map_err(|error| match error.kind() {
            io::ErrorKind::WouldBlock => "该事件源已被占用，请先停止原监听或等待租约失效。",
            io::ErrorKind::InvalidInput => "事件源名称无效，请使用小写字母开头的本地来源标识。",
            _ => "无法建立本地事件信箱，请检查目录和权限。",
        })?;
        let now = Instant::now();
        let sub = Subscription {
            owner,
            policy,
            until: now + Duration::from_secs(minutes * 60),
            inbox,
            feed: Feed::default(),
            next: now,
            decisions: 0,
            failures: 0,
            lifetime: shared.shutdown.child_token(),
            last_error: None,
            last_spoken: None,
        };
        let status = sub.status(&source);
        tracing::info!(
            source,
            minutes,
            mode = %status["mode"],
            "已启动会话陪伴订阅"
        );
        self.0.insert(source, sub);
        Ok(status)
    }

    fn control(&mut self, shared: &Shared, owner: Owner, action: Action) -> Result<Value, String> {
        if !owner.current(shared) {
            return Err("会话或账号已失效。".into());
        }
        match action {
            Action::Start {
                source,
                mode,
                notices,
                minutes,
            } => self.start(
                shared,
                owner,
                source,
                Policy::new(mode, notices)?,
                minutes.unwrap_or(DEFAULT_MINUTES),
            ),
            Action::Stop { source } => {
                Ok(json!({"stopped":self.stop(owner.session, source.as_deref())}))
            }
            Action::Status { source } => {
                let subscriptions: Vec<_> = self
                    .0
                    .iter()
                    .filter(|(name, sub)| {
                        sub.owner == owner && source.as_ref().is_none_or(|s| s == *name)
                    })
                    .map(|(name, sub)| sub.status(name))
                    .collect();
                Ok(json!({"subscriptions":subscriptions}))
            }
            Action::Recent { source } => {
                let sub = self
                    .0
                    .get(&source)
                    .filter(|sub| sub.owner == owner)
                    .ok_or("当前会话未订阅该来源。")?;
                Ok(
                    json!({"subscription":sub.status(&source), "untrusted_events":sub.feed.recent(RECENT_LIMIT)}),
                )
            }
        }
    }

    fn command(&mut self, shared: &Shared, command: Command) {
        match command {
            Command::Interrupt => unreachable!("Interrupt is handled by the async worker"),
            Command::Forget(session) => {
                self.stop(session, None);
            }
            Command::Control {
                owner,
                requester,
                action,
                cancelled,
                reply,
            } => {
                if cancelled.is_cancelled() || reply.is_closed() {
                    return;
                }
                let binding = match requester {
                    RequestSource::Codex(binding) => Some(binding),
                    RequestSource::Api => None,
                };
                let start = match &action {
                    Action::Start { source, .. } => Some(source.clone()),
                    _ => None,
                };
                let result = self.control(
                    shared,
                    Owner {
                        session: owner,
                        binding,
                    },
                    action,
                );
                let accepted = result.is_ok();
                if (cancelled.is_cancelled() || reply.send(result).is_err())
                    && accepted
                    && let Some(source) = start
                {
                    self.stop(owner, Some(&source));
                }
            }
        }
    }

    fn schedule(&mut self, shared: &Shared) -> Option<Job> {
        shared.sessions.while_idle(|| ())?;
        let now = Instant::now();
        let (source, sub) = self
            .0
            .iter_mut()
            .filter(|(_, sub)| {
                !sub.paused()
                    && sub.next <= now
                    && sub.policy.ready(&sub.feed)
                    && !shared.tools.has_work(sub.owner.session)
            })
            .min_by_key(|(_, sub)| sub.next)?;
        let (trigger, interval) = sub.policy.take(&mut sub.feed)?;
        sub.next = now + interval;
        sub.decisions += 1;
        Some(Job {
            source: source.clone(),
            owner: sub.owner,
            until: sub.until,
            trigger,
            last_spoken: sub.last_spoken.clone(),
            grant: sub.lifetime.clone(),
            cancel: sub.lifetime.child_token(),
        })
    }

    fn finish(&mut self, job: Job, outcome: Outcome) {
        if job.grant.is_cancelled()
            || (job.cancel.is_cancelled() && !matches!(outcome, Ok(Some(_))))
        {
            return;
        }
        let sub = self
            .0
            .get_mut(&job.source)
            .unwrap_or_else(|| panic!("Active companion {} lost its subscription", job.source));
        match outcome {
            Ok(spoken) => {
                sub.failures = 0;
                sub.last_error = None;
                if let Some(text) = spoken {
                    tracing::debug!(source = job.source, "已播放陪伴语音");
                    sub.last_spoken = Some(text);
                }
            }
            Err(reason) => {
                sub.last_error = Some(reason);
                sub.failures += 1;
                tracing::warn!(
                    source = job.source,
                    reason,
                    failures = sub.failures,
                    "陪伴响应未完成"
                );
            }
        }
    }
}

pub(super) async fn run(shared: Arc<Shared>, mut commands: mpsc::UnboundedReceiver<Command>) {
    let mut listeners = Listeners::default();
    let mut jobs = JoinSet::new();
    let mut interrupt = CancellationToken::new();
    let mut ticks = tokio::time::interval(POLL);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let command = tokio::select! {
            biased;
            () = shared.shutdown.cancelled() => break,
            Some(command) = commands.recv() => match command {
                Command::Interrupt => { interrupt.cancel(); continue; }
                other => Some(other),
            },
            Some(joined) = jobs.join_next(), if !jobs.is_empty() => {
                let (job, outcome) = joined.unwrap_or_else(|reason| panic!("Companion reaction task failed: {reason}"));
                listeners.finish(job, outcome);
                continue;
            }
            _ = ticks.tick(), if !listeners.0.is_empty() => None,
        };
        // Directory scans and lease replacement must not block the single chat executor.
        let state = Arc::clone(&shared);
        let idle = jobs.is_empty();
        let next;
        (listeners, next) = tokio::task::spawn_blocking(move || {
            let job = if let Some(command) = command {
                listeners.command(&state, command);
                None
            } else {
                listeners.0.retain(|source, sub| sub.poll(&state, source));
                if idle {
                    listeners.schedule(&state)
                } else {
                    None
                }
            };
            (listeners, job)
        })
        .await
        .unwrap_or_else(|reason| panic!("Companion inbox task failed: {reason}"));
        if let Some(job) = next {
            interrupt = job.cancel.clone();
            let state = Arc::clone(&shared);
            jobs.spawn_local(async move {
                let outcome = job.react(&state).await;
                (job, outcome)
            });
        }
    }
    interrupt.cancel();
    tokio::task::spawn_blocking(move || drop(listeners))
        .await
        .unwrap_or_else(|reason| panic!("Companion cleanup failed: {reason}"));
    jobs.join_all().await;
}
