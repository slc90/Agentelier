use super::{
    Completion, ReplyReader, ReplySettings, RequestPayload, RequestSource, prefix::Snapshot,
};
use crate::{
    ApiKey,
    service::{self, RequestFailure, SendError},
};
use agentelier_agent_account::{AccessCredential, AccountBinding, ModelSendError, OutputBoundary};
use agentelier_agent_models::ChatChannel;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, RequestBuilder, StatusCode, Version};
use reqwest_websocket::{CloseCode, Message, Upgrade, WebSocket};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::{sync::oneshot, time::timeout};

const UPGRADE_TIMEOUT: Duration = Duration::from_secs(5);
const UPGRADE_BACKOFF: Duration = Duration::from_secs(60);
const IDLE_LIMIT: Duration = Duration::from_mins(3);
const MAX_IDLE: usize = 8;
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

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

#[derive(Serialize)]
struct Create<'a> {
    #[serde(rename = "type")]
    event: &'static str,
    #[serde(flatten)]
    settings: &'a ReplySettings<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_response_id: Option<&'a str>,
    input: &'a [Cow<'a, Value>],
}

struct Prefix {
    response: String,
    count: usize,
    digest: [u8; 32],
}

struct Connection {
    socket: WebSocket,
    includes_reasoning: bool,
    prefix: Option<Prefix>,
}

struct Idle {
    owner: Owner,
    session: Option<String>,
    take: oneshot::Sender<oneshot::Sender<Connection>>,
}

#[derive(Default)]
struct Registry {
    idle: VecDeque<Idle>,
    backoff: Vec<(ChatChannel, Instant)>,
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
        self.registry()
            .idle
            .retain(|slot| slot.session.as_deref() != Some(session));
    }

    async fn take(&self, session: &str, owner: &Owner) -> Option<Connection> {
        let idle = {
            let mut registry = self.registry();
            registry.idle.retain(|slot| {
                !slot.take.is_closed()
                    && (slot.session.as_deref() != Some(session) || slot.owner == *owner)
            });
            let index = registry
                .idle
                .iter()
                .position(|slot| slot.session.as_deref() == Some(session))
                .or_else(|| {
                    registry
                        .idle
                        .iter()
                        .position(|slot| slot.session.is_none() && slot.owner == *owner)
                })?;
            registry.idle.remove(index)?
        };
        let (send, receive) = oneshot::channel();
        idle.take.send(send).ok()?;
        receive.await.ok()
    }

    fn park(&self, session: Option<&str>, owner: Owner, mut connection: Connection) {
        let (take, mut checkout) = oneshot::channel();
        {
            let mut registry = self.registry();
            registry
                .idle
                .retain(|slot| slot.session.as_deref() != session && !slot.take.is_closed());
            if registry.idle.len() == MAX_IDLE {
                registry.idle.pop_front();
            }
            registry.idle.push_back(Idle {
                session: session.map(str::to_owned),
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
                    frame = connection.socket.next() => match frame {
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                        Some(Ok(Message::Text(text))) => {
                            let Ok(event) = serde_json::from_str::<Value>(&text) else { return };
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
                    connection.socket.close(CloseCode::Normal, None),
                )
                .await,
            );
        });
    }

    pub(crate) async fn warm(&self, client: &Client, credential: &AccessCredential) {
        let auth = Authorization::Codex(credential);
        let owner = auth.owner();
        if self
            .registry()
            .idle
            .iter()
            .any(|slot| slot.session.is_none() && slot.owner == owner && !slot.take.is_closed())
        {
            return;
        }
        // No session data or response.create until a request claims the socket.
        if let Some(connection) = self.connect(client, auth, None, ChatChannel::Codex).await {
            self.park(None, owner, connection);
        }
    }

    async fn connect(
        &self,
        client: &Client,
        auth: Authorization<'_>,
        session: Option<&str>,
        channel: ChatChannel,
    ) -> Option<Connection> {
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
            if let Some(id) = session {
                request = request.header("session-id", id);
            }
        }
        let mut status = None;
        let open = async {
            let response = request.upgrade().send().await?;
            status = Some(response.status().as_u16());
            let includes_reasoning = response.headers().contains_key("x-reasoning-included");
            let socket = response.into_websocket().await?;
            Ok::<_, reqwest_websocket::Error>(Connection {
                socket,
                includes_reasoning,
                prefix: None,
            })
        };
        let upgrade = timeout(UPGRADE_TIMEOUT, open).await;
        let connect_ms = start.elapsed().as_millis();
        if let Ok(Ok(connection)) = upgrade {
            tracing::debug!(
                session,
                ?channel,
                connect_ms,
                warmup = session.is_none(),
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
) -> (String, usize) {
    let resume = previous.filter(|prefix| {
        prefix.count < payload.input.len() && signature.digest(prefix.count, &[]) == prefix.digest
    });
    let start = resume.map_or(0, |prefix| prefix.count);
    let body = serde_json::to_string(&Create {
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
        (payload, signature): (&RequestPayload<'_>, &Snapshot),
        reader: &mut ReplyReader<'_, '_>,
        boundary: &mut OutputBoundary,
    ) -> Result<Option<Completion>, SendError> {
        let session = payload
            .settings
            .prompt_cache_key
            .unwrap_or_else(|| panic!("Chat request missing session ID"));
        let owner = auth.owner();
        let channel = owner.channel();
        let idle = self.take(session, &owner).await;
        let reused = idle.is_some();
        let mut connection = match idle {
            Some(connection) => connection,
            None => {
                let Some(connection) = self.connect(client, auth, Some(session), channel).await
                else {
                    return Ok(None);
                };
                connection
            }
        };
        loop {
            let encoding = Instant::now();
            let (body, skipped) = frame(payload, signature, connection.prefix.as_ref());
            tracing::debug!(
                session,
                ?channel,
                reused,
                skipped,
                sent_items = payload.input.len() - skipped,
                body_bytes = body.len(),
                prepare_us = encoding.elapsed().as_micros(),
                "已准备 WebSocket 模型请求"
            );
            let start = Instant::now();
            let sent = timeout(
                service::RESPONSE_IDLE_TIMEOUT,
                connection.socket.send(Message::Text(body)),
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
                return Ok(None);
            }
            let send_ms = start.elapsed().as_millis();
            let mut first_event = None;
            let mut started = false;
            let mut last_event = Instant::now();
            loop {
                let next = timeout(service::RESPONSE_IDLE_TIMEOUT, connection.socket.next()).await;
                let text = match next {
                    Ok(Some(Ok(Message::Text(text)))) => text,
                    Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                    failure => {
                        let (cause, close_code) = match failure {
                            Err(_) => ("idle_timeout", None),
                            Ok(None) => ("eof", None),
                            Ok(Some(Err(_))) => ("transport", None),
                            Ok(Some(Ok(Message::Close { code, .. }))) => ("closed", Some(code)),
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
                        if !started {
                            return Ok(None);
                        }
                        return Err(ModelSendError {
                            status: None,
                            cause: RequestFailure::Interrupted(
                                "会话 WebSocket 在回复完成前断开".into(),
                            ),
                        });
                    }
                };
                let event: Value = serde_json::from_str(&text)
                    .inspect_err(|error| {
                        tracing::error!(
                            session,
                            ?channel,
                            line = error.line(),
                            column = error.column(),
                            frame_bytes = text.len(),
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
                        tracing::debug!(session, "续答标识失效，在当前连接重发完整上下文");
                        connection.prefix = None;
                        break;
                    }
                    if error["code"] == "websocket_connection_limit_reached"
                        || error["code"] == "websocket_message_too_large"
                        || event["status"] == 413
                    {
                        tracing::debug!(session, "WebSocket 传输受限，改用 HTTP");
                        return Ok(None);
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
                    self.park(Some(session), owner, connection);
                    return Ok(Some(completion));
                }
            }
        }
    }
}
