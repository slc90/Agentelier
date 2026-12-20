use super::{
    Completion, InputItem, ReplyReader, ReplySettings, RequestPayload, RequestSource,
    prefix::Snapshot,
};
use crate::{
    ApiKey,
    service::{self, RequestFailure, SendError},
};
use agentelier_agent_account::{AccessCredential, AccountBinding, ModelSendError, OutputBoundary};
use agentelier_agent_models::ChatChannel;
use futures_util::SinkExt;
use reqwest::{Client, RequestBuilder, StatusCode, Version, header};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{sync::oneshot, time::timeout};
use tokio_util::io::InspectWriter;
use tungstenite::handshake::{client::generate_key, derive_accept_key};
use yawc::{Frame, OpCode, Options, Role, WebSocket, close::CloseCode};

const UPGRADE_TIMEOUT: Duration = Duration::from_secs(5);
const UPGRADE_BACKOFF: Duration = Duration::from_secs(60);
const IDLE_LIMIT: Duration = Duration::from_mins(3);
const MAX_IDLE: usize = 8;
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
const SESSION_HTTP_WINDOW: Duration = Duration::from_mins(10);
const CODEX_HTTP_THRESHOLD: usize = 1536 * 1024;
const MAX_VIEW_REPLAY_BYTES: usize = 6 * 1024 * 1024;
const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

pub(super) enum Outcome<T> {
    Complete(T),
    Http,
    Disconnected,
}

#[derive(Clone, Copy)]
pub(super) enum Authorization<'a> {
    Codex(&'a AccessCredential),
    Api(&'a ApiKey),
}

impl Authorization<'_> {
    pub(super) fn authorize(self, builder: RequestBuilder) -> RequestBuilder {
        match self {
            Self::Codex(credential) => service::authorize(builder, credential),
            Self::Api(key) => key.authorize(builder),
        }
    }

    pub(super) fn source(self) -> RequestSource {
        match self {
            Self::Codex(credential) => RequestSource::Codex(credential.binding()),
            Self::Api(_) => RequestSource::Api,
        }
    }

    fn owner(self) -> Owner {
        match self {
            Self::Codex(credential) => Owner::Codex(
                credential.binding(),
                Sha256::digest(credential.token()).into(),
            ),
            Self::Api(key) => Owner::Api(key.fingerprint()),
        }
    }
}

#[derive(PartialEq, Eq)]
enum Owner {
    Codex(AccountBinding, [u8; 32]),
    Api([u8; 32]),
}

impl Owner {
    fn channel(&self) -> ChatChannel {
        match self {
            Self::Codex(..) => ChatChannel::Codex,
            Self::Api(_) => ChatChannel::Api,
        }
    }
}

pub(super) const TURN_STATE: &str = "x-codex-turn-state";

// A pooled socket may outlive the turn. Its upgrade token belongs only to its first user.
pub struct ReplyTurn {
    pub(super) session: String,
    route: Mutex<Option<(Owner, header::HeaderValue)>>,
}

impl ReplyTurn {
    pub fn new(session: String) -> Self {
        Self {
            session,
            route: Mutex::new(None),
        }
    }

    fn route(&self) -> MutexGuard<'_, Option<(Owner, header::HeaderValue)>> {
        self.route
            .lock()
            .unwrap_or_else(|_| panic!("Turn routing state poisoned"))
    }

    pub(super) fn bind(&self, auth: Authorization<'_>) {
        let mut route = self.route();
        if route
            .as_ref()
            .is_some_and(|(owner, _)| *owner != auth.owner())
        {
            *route = None;
        }
    }

    pub(super) fn capture(&self, auth: Authorization<'_>, token: Option<header::HeaderValue>) {
        if let (Authorization::Codex(_), Some(mut token)) = (auth, token)
            && token.to_str().is_ok_and(|value| !value.is_empty())
        {
            token.set_sensitive(true);
            let mut route = self.route();
            if route.is_none() {
                *route = Some((auth.owner(), token));
                tracing::debug!(session = %self.session, "已取得本轮 Codex 路由标识");
            }
        }
    }

    pub(super) fn token(&self) -> Option<header::HeaderValue> {
        self.route().as_ref().map(|(_, token)| token.clone())
    }
}

pub(super) fn routed(builder: RequestBuilder, turn: Option<&ReplyTurn>) -> RequestBuilder {
    match turn.and_then(ReplyTurn::token) {
        Some(value) => builder.header(TURN_STATE, value),
        None => builder,
    }
}

#[derive(Serialize)]
struct Create<'a> {
    #[serde(rename = "type")]
    event: &'static str,
    #[serde(flatten)]
    settings: &'a ReplySettings<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_response_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_metadata: Option<std::collections::BTreeMap<&'static str, &'a str>>,
    input: &'a [InputItem<'a>],
}

struct Prefix {
    response: String,
    count: usize,
    digest: [u8; 32],
}

type MeteredStream = InspectWriter<reqwest::Upgraded, Box<dyn FnMut(&[u8]) + Send + Sync>>;

struct Connection {
    deflate: bool,
    upgrade_token: Option<header::HeaderValue>,
    socket: WebSocket<MeteredStream>,
    written: Arc<AtomicU64>,
    max_message_bytes: Option<usize>,
    includes_reasoning: bool,
    prefix: Option<Prefix>,
}

struct Idle {
    owner: Owner,
    session: String,
    take: oneshot::Sender<oneshot::Sender<Connection>>,
}

#[derive(Default)]
struct Registry {
    idle: VecDeque<Idle>,
    backoff: Vec<(ChatChannel, Instant)>,
    http_sessions: Vec<(String, Owner, Instant)>,
}

#[derive(Default)]
pub(crate) struct Pool(Mutex<Registry>);

impl Pool {
    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Chat socket registry was poisoned"))
    }

    pub(crate) fn forget(&self, session: &str) {
        let mut registry = self.registry();
        registry.http_sessions.retain(|(id, _, _)| id != session);
        registry.idle.retain(|slot| slot.session != session);
    }

    fn prefer_http(&self, session: &str, owner: Owner) {
        let mut registry = self.registry();
        registry
            .http_sessions
            .retain(|(id, _, until)| id != session && *until > Instant::now());
        registry.http_sessions.push((
            session.to_owned(),
            owner,
            Instant::now() + SESSION_HTTP_WINDOW,
        ));
    }

    async fn take(&self, session: &str, owner: &Owner) -> Option<Connection> {
        let idle = {
            let mut registry = self.registry();
            registry.idle.retain(|slot| {
                !slot.take.is_closed() && (slot.session != session || slot.owner == *owner)
            });
            let index = registry
                .idle
                .iter()
                .position(|slot| slot.session == session)?;
            registry.idle.remove(index)?
        };
        let (send, receive) = oneshot::channel();
        idle.take.send(send).ok()?;
        receive.await.ok()
    }

    fn park(&self, session: &str, owner: Owner, mut connection: Connection) {
        let (take, mut checkout) = oneshot::channel();
        {
            let mut registry = self.registry();
            registry
                .idle
                .retain(|slot| slot.session != session && !slot.take.is_closed());
            if registry.idle.len() == MAX_IDLE {
                registry.idle.pop_front();
            }
            registry.idle.push_back(Idle {
                session: session.to_owned(),
                owner,
                take,
            });
        }
        // Keep reading control frames while the user or a tool is busy. A cancelled
        // in-flight request never returns here, so its unread events cannot leak.
        tokio::spawn(async move {
            let idle = tokio::time::sleep(IDLE_LIMIT);
            tokio::pin!(idle);
            loop {
                tokio::select! {
                    request = &mut checkout => {
                        if let Ok(sender) = request {
                            drop(sender.send(connection));
                            return;
                        }
                        break;
                    }
                    () = &mut idle => break,
                    frame = connection.socket.next_frame() => match frame {
                        Ok(frame) if matches!(frame.opcode(), OpCode::Ping | OpCode::Pong) => {}
                        Ok(frame) if frame.opcode() == OpCode::Text => {
                            let Ok(event) = serde_json::from_slice::<Value>(frame.payload()) else { return };
                            if event["type"].as_str().is_none_or(|kind| kind == "error" || kind.starts_with("response.")) {
                                return;
                            }
                        }
                        _ => return,
                    },
                }
            }
            drop(
                timeout(
                    CLOSE_TIMEOUT,
                    connection.socket.send(Frame::close(CloseCode::Normal, "")),
                )
                .await,
            );
        });
    }

    async fn connect(
        &self,
        client: &Client,
        auth: Authorization<'_>,
        turn: &ReplyTurn,
        channel: ChatChannel,
    ) -> Option<Connection> {
        let session = turn.session.as_str();
        if self
            .registry()
            .backoff
            .iter()
            .any(|&(which, until)| channel == which && until > Instant::now())
        {
            return None;
        }
        let start = Instant::now();
        let mut request = auth.authorize(
            client
                .get(service::endpoint(channel))
                .version(Version::HTTP_11),
        );
        if channel == ChatChannel::Codex {
            request = request.header("OpenAI-Beta", "responses_websockets=2026-02-06");
            request = request.header("session-id", session);
        }
        let mut status = None;
        let mut deflate = false;
        let open = async {
            // Keep reqwest's proxy and TLS settings and inspect the upgrade headers
            // before handing the negotiated stream to the frame codec.
            let key = generate_key();
            let response = routed(request, Some(turn))
                .header(header::CONNECTION, "Upgrade")
                .header(header::UPGRADE, "websocket")
                .header(header::SEC_WEBSOCKET_KEY, &key)
                .header(header::SEC_WEBSOCKET_VERSION, "13")
                .header(header::SEC_WEBSOCKET_EXTENSIONS, "permessage-deflate")
                .send()
                .await
                .ok()?;
            status = Some(response.status().as_u16());
            let headers = response.headers();
            let token = |name, expected: &str| {
                headers
                    .get_all(name)
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .flat_map(|v| v.split(','))
                    .any(|v| v.trim().eq_ignore_ascii_case(expected))
            };
            if response.status() != StatusCode::SWITCHING_PROTOCOLS
                || !token(header::CONNECTION, "upgrade")
                || !token(header::UPGRADE, "websocket")
                || headers.get(header::SEC_WEBSOCKET_ACCEPT)?.as_bytes()
                    != derive_accept_key(key.as_bytes()).as_bytes()
                || headers.contains_key(header::SEC_WEBSOCKET_PROTOCOL)
            {
                return None;
            }
            let upgrade_token = headers.get(TURN_STATE).cloned();
            let includes_reasoning = headers.contains_key("x-reasoning-included");
            let max_message_bytes = headers
                .get("x-codex-websocket-max-message-bytes")
                .and_then(|value| value.to_str().ok()?.parse().ok());
            let extensions = headers.get(header::SEC_WEBSOCKET_EXTENSIONS).cloned();
            let extensions = extensions
                .as_ref()
                .map(|value| value.to_str())
                .transpose()
                .ok()?;
            if let Some(value) = extensions {
                if value.split(';').next()?.trim() != "permessage-deflate" || value.contains(',') {
                    return None;
                }
                deflate = true;
            }
            let written = Arc::new(AtomicU64::new(0));
            let bytes = Arc::clone(&written);
            let stream: MeteredStream = InspectWriter::new(
                response.upgrade().await.ok()?,
                Box::new(move |chunk: &[u8]| {
                    bytes.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                }),
            );
            let socket = WebSocket::from_stream_with_extensions(
                stream,
                Role::Client,
                extensions,
                Options::default()
                    .with_balanced_compression()
                    .with_limits(MAX_FRAME_BYTES, MAX_RESPONSE_BYTES)
                    .with_utf8(),
            )
            .ok()?;
            Some(Connection {
                deflate,
                upgrade_token,
                socket,
                written,
                max_message_bytes,
                includes_reasoning,
                prefix: None,
            })
        };
        let upgrade = timeout(UPGRADE_TIMEOUT, open).await;
        let connect_ms = start.elapsed().as_millis();
        if let Ok(Some(connection)) = upgrade {
            tracing::debug!(
                session,
                ?channel,
                connect_ms,
                deflate,
                max_message_bytes = connection.max_message_bytes,
                "会话 WebSocket 已连接"
            );
            return Some(connection);
        }
        let mut registry = self.registry();
        registry.backoff.retain(|&(which, _)| which != channel);
        registry
            .backoff
            .push((channel, Instant::now() + UPGRADE_BACKOFF));
        tracing::warn!(
            session,
            ?channel,
            connect_ms,
            ?status,
            timed_out = upgrade.is_err(),
            "无法升级会话连接，暂用 HTTP"
        );
        None
    }
}

fn frame(
    payload: &RequestPayload<'_>,
    signature: &Snapshot,
    previous: Option<&Prefix>,
    turn: &ReplyTurn,
) -> (String, usize) {
    let resume = previous.filter(|prefix| {
        prefix.count < payload.input.len() && signature.digest(prefix.count, &[]) == prefix.digest
    });
    let start = resume.map_or(0, |prefix| prefix.count);
    let token = turn.token();
    let body = serde_json::to_string(&Create {
        client_metadata: token
            .as_ref()
            .and_then(|v| v.to_str().ok())
            .map(|value| std::collections::BTreeMap::from([(TURN_STATE, value)])),
        event: "response.create",
        settings: &payload.settings,
        previous_response_id: resume.map(|prefix| prefix.response.as_str()),
        input: &payload.input[start..],
    })
    .unwrap_or_else(|error| panic!("Cannot encode WebSocket model request: {error}"));
    (body, start)
}

impl Pool {
    pub(super) async fn reply(
        &self,
        client: &Client,
        auth: Authorization<'_>,
        (payload, signature, turn): (&RequestPayload<'_>, &Snapshot, &ReplyTurn),
        reader: &mut ReplyReader<'_, '_>,
        boundary: &mut OutputBoundary,
    ) -> Result<Outcome<Completion>, SendError> {
        let session = payload
            .settings
            .prompt_cache_key
            .unwrap_or_else(|| panic!("Chat request missing session ID"));
        let owner = auth.owner();
        let channel = owner.channel();
        {
            let mut registry = self.registry();
            registry
                .http_sessions
                .retain(|(_, _, until)| *until > Instant::now());
            if registry
                .http_sessions
                .iter()
                .any(|(id, auth, _)| id == session && *auth == owner)
            {
                return Ok(Outcome::Http);
            }
        }
        let mut idle = self.take(session, &owner).await;
        let reused = idle.is_some();
        loop {
            let encoding = Instant::now();
            let previous = idle
                .as_ref()
                .and_then(|connection| connection.prefix.as_ref());
            let (body, skipped) = frame(payload, signature, previous, turn);
            let prepare_us = encoding.elapsed().as_micros();
            // HTTP cannot seed the next socket delta. Allow a bounded full replay
            // of view history, never a large incremental upload.
            let large = channel == ChatChannel::Codex && body.len() >= CODEX_HTTP_THRESHOLD;
            if large
                && (skipped != 0
                    || body.len() > MAX_VIEW_REPLAY_BYTES
                    || body
                        .len()
                        .saturating_sub(payload.view_sizes().map(|(_, bytes)| bytes).sum())
                        >= CODEX_HTTP_THRESHOLD)
            {
                tracing::debug!(
                    session,
                    skipped,
                    body_bytes = body.len(),
                    "大请求直接使用 Codex HTTP 传输"
                );
                return Ok(Outcome::Http);
            }
            let mut connection = match idle.take() {
                Some(connection) => connection,
                None => {
                    let Some(connection) = self.connect(client, auth, turn, channel).await else {
                        return Ok(Outcome::Http);
                    };
                    connection
                }
            };
            if large && (!connection.deflate || connection.max_message_bytes.is_none()) {
                tracing::debug!(session, deflate = connection.deflate, limit = ?connection.max_message_bytes,
                    "连接未协商压缩或消息上限，使用 HTTP 恢复看图历史");
                self.prefer_http(session, owner);
                return Ok(Outcome::Http);
            }
            turn.capture(auth, connection.upgrade_token.take());
            if let Some(limit) = connection.max_message_bytes
                && body.len() > limit
            {
                tracing::debug!(
                    session,
                    ?channel,
                    limit,
                    body_bytes = body.len(),
                    "请求超过连接声明的消息上限，改用 HTTP"
                );
                self.prefer_http(session, owner);
                return Ok(Outcome::Http);
            }
            let body_bytes = body.len();
            let before = connection.written.load(Ordering::Relaxed);
            let start = Instant::now();
            let sent = timeout(
                service::RESPONSE_IDLE_TIMEOUT,
                connection.socket.send(Frame::text(body)),
            )
            .await;
            if !matches!(sent, Ok(Ok(()))) {
                tracing::warn!(
                    session,
                    ?channel,
                    reused,
                    timed_out = sent.is_err(),
                    elapsed_ms = start.elapsed().as_millis(),
                    "WebSocket 发送失败，改用 HTTP 发送完整请求"
                );
                self.prefer_http(session, owner);
                return Ok(Outcome::Disconnected);
            }
            let send_ms = start.elapsed().as_millis();
            tracing::debug!(
                session,
                ?channel,
                reused,
                skipped,
                sent_items = payload.input.len() - skipped,
                body_bytes,
                sent_bytes = connection.written.load(Ordering::Relaxed) - before,
                prepare_us,
                send_ms,
                "已发送 WebSocket 模型请求"
            );
            let mut first_event = None;
            let mut started = false;
            let mut last_event = Instant::now();
            loop {
                let next = timeout(
                    service::RESPONSE_IDLE_TIMEOUT,
                    connection.socket.next_frame(),
                )
                .await;
                let text = match next {
                    Ok(Ok(frame)) if frame.opcode() == OpCode::Text => frame,
                    Ok(Ok(frame)) if matches!(frame.opcode(), OpCode::Ping | OpCode::Pong) => {
                        continue;
                    }
                    failure => {
                        let (cause, close_code) = match failure {
                            Err(_) => ("idle_timeout", None),
                            Ok(Err(_)) => ("transport", None),
                            Ok(Ok(frame)) if frame.opcode() == OpCode::Close => {
                                ("closed", frame.close_code())
                            }
                            _ => ("unexpected_frame", None),
                        };
                        tracing::warn!(
                            session,
                            ?channel,
                            reused,
                            started,
                            cause,
                            ?close_code,
                            elapsed_ms = start.elapsed().as_millis(),
                            last_event_ms = last_event.elapsed().as_millis(),
                            http_fallback = !started,
                            "WebSocket 在完成事件前中断"
                        );
                        self.prefer_http(session, owner);
                        if !started {
                            return Ok(Outcome::Disconnected);
                        }
                        return Err(ModelSendError {
                            status: None,
                            cause: RequestFailure::Interrupted(
                                "会话 WebSocket 在回复完成前断开".into(),
                            ),
                        });
                    }
                };
                let event: Value = serde_json::from_slice(text.payload())
                    .inspect_err(|error| {
                        tracing::error!(
                            session,
                            ?channel,
                            line = error.line(),
                            column = error.column(),
                            frame_bytes = text.payload().len(),
                            "无法解析 WebSocket 响应帧"
                        )
                    })
                    .map_err(|error| service::protocol_error(error.to_string()))?;
                let event_gap = last_event.elapsed();
                last_event = Instant::now();
                let kind = event["type"].as_str().unwrap_or_default();
                if kind.starts_with("response.") {
                    first_event.get_or_insert_with(|| start.elapsed().as_millis());
                }
                if !started && matches!(kind, "error" | "response.failed") {
                    let error = event.pointer("/response/error").unwrap_or(&event["error"]);
                    let reason = error["message"].as_str().unwrap_or_default();
                    if skipped != 0
                        && (error["code"] == "previous_response_not_found"
                            || error["param"] == "previous_response_id"
                            || reason.contains("previous_response_id"))
                    {
                        tracing::debug!(session, "续答标识失效，按完整上下文重新选择传输方式");
                        connection.prefix = None;
                        idle = Some(connection);
                        break;
                    }
                    if error["code"] == "websocket_connection_limit_reached"
                        || error["code"] == "websocket_message_too_large"
                        || event["status"] == 413
                    {
                        tracing::debug!(session, "WebSocket 传输受限，改用 HTTP");
                        self.prefer_http(session, owner);
                        return Ok(Outcome::Http);
                    }
                }
                let status = event["status"]
                    .as_u64()
                    .and_then(|status| u16::try_from(status).ok())
                    .and_then(|status| StatusCode::from_u16(status).ok());
                let done = kind == "response.completed";
                let response_id = if done {
                    event
                        .pointer("/response/id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                } else {
                    None
                };
                if !started
                    && (matches!(
                        kind,
                        "response.output_text.delta"
                            | "response.refusal.delta"
                            | "response.completed"
                            | "response.output_item.done"
                    ) || kind == "response.output_item.added"
                        && event["item"]["type"] == "function_call")
                {
                    started = true;
                    tracing::debug!(session, send_ms, first_event_ms=?first_event, first_output_ms=start.elapsed().as_millis(), kind, "已收到 WebSocket 模型首段输出");
                }
                let event =
                    service::check_event(event, "websocket", start.elapsed(), event_gap, session)
                        .map_err(|mut error| {
                        error.status = status;
                        error
                    })?;
                if let Some(completion) = reader.accept(
                    event,
                    boundary,
                    auth.source(),
                    connection.includes_reasoning,
                )? {
                    if let Some(response) = response_id {
                        connection.prefix = Some(Prefix {
                            count: payload.input.len() + completion.items.len(),
                            digest: signature.digest(payload.input.len(), &completion.items),
                            response,
                        });
                    } else {
                        connection.prefix = None;
                    }
                    self.park(session, owner, connection);
                    return Ok(Outcome::Complete(completion));
                }
            }
        }
    }
}
