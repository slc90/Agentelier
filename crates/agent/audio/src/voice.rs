use agentelier_agent_voice as inference;
use serde::Deserialize;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info};
use uuid::Uuid as SessionId;

mod playback;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
pub enum VoiceModel {
    ZonoMini,
    Breeze,
}

impl VoiceModel {
    fn directory(self) -> &'static str {
        match self {
            Self::ZonoMini => "ZonoMini",
            Self::Breeze => "BreezeInt4",
        }
    }
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceEmotion {
    #[default]
    Natural,
    Calm,
    Happy,
    Excited,
    Surprised,
    Confused,
    Sad,
    Annoyed,
    Disgusted,
    Impatient,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceSample {
    pub mouth: f32,
    pub brightness: f32,
    pub accent: f32,
    pub emotion: VoiceEmotion,
    pub intensity: f32,
    pub emphasis: bool,
}

pub struct Segment {
    pub end: usize,
    pub emotion: VoiceEmotion,
    pub intensity: f32,
    pub emphasis: bool,
}

pub struct Utterance {
    pub body: Value,
    pub segments: Vec<Segment>,
    pub original_offsets: Vec<usize>,
}

impl Utterance {
    fn characters(&self) -> usize {
        self.segments
            .last()
            .unwrap_or_else(|| panic!("Speech must have at least one segment"))
            .end
    }
}

enum Status {
    Starting,
    Ready,
    Synthesizing,
    Playing(Option<VoiceSample>, Arc<PlaybackControl>),
}

pub(crate) struct PlaybackControl {
    endpoint: Option<String>,
    replaced: CancellationToken,
    listeners: AtomicUsize,
}

impl PlaybackControl {
    pub(crate) fn echo_matches(&self, reference: Option<&str>) -> bool {
        reference.is_some() && self.endpoint.as_deref() == reference
    }

    fn ducked(&self) -> bool {
        self.listeners.load(Ordering::Relaxed) != 0
    }
}

// Speaker verification can finish after a new utterance has started. Each
// segment must release and interrupt only the playback it actually heard.
pub(crate) struct Ducking(Arc<PlaybackControl>);

impl Ducking {
    pub(crate) fn begin(playback: &Arc<PlaybackControl>) -> Self {
        playback.listeners.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(playback))
    }

    pub(crate) fn matches(&self, playback: &Arc<PlaybackControl>) -> bool {
        Arc::ptr_eq(&self.0, playback)
    }

    pub(crate) fn interrupt(&self) {
        self.0.replaced.cancel();
    }
}

impl Drop for Ducking {
    fn drop(&mut self) {
        self.0.listeners.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Voice {
    model: VoiceModel,
    sender: mpsc::UnboundedSender<Request>,
    status: watch::Receiver<Status>,
    active: Mutex<CancellationToken>,
}

pub struct Service {
    model: VoiceModel,
    root: PathBuf,
    requests: mpsc::UnboundedReceiver<Request>,
    status: watch::Sender<Status>,
}

type ReportSpeech = Box<dyn FnMut(usize) + Send + Sync>;

struct Request {
    report: ReportSpeech,
    session: Option<SessionId>,
    utterance: Utterance,
    replaced: CancellationToken,
    cancel: CancellationToken,
    result: Option<oneshot::Sender<Progress>>,
}

pub struct Progress {
    pub characters: usize,
    pub interrupted: bool,
}

impl Progress {
    fn interrupted(characters: usize) -> Self {
        Self {
            characters,
            interrupted: true,
        }
    }
}

impl Voice {
    pub fn model(&self) -> VoiceModel {
        self.model
    }

    pub fn connect(lumi_space: &Path, model: VoiceModel) -> (Self, Service) {
        let (sender, requests) = mpsc::unbounded_channel();
        let (status, observer) = watch::channel(Status::Starting);
        (
            Self {
                model,
                sender,
                status: observer,
                active: Mutex::default(),
            },
            Service {
                model,
                root: lumi_space.join("voices").join(model.directory()),
                requests,
                status,
            },
        )
    }

    fn current(&self) -> MutexGuard<'_, CancellationToken> {
        self.active
            .lock()
            .unwrap_or_else(|_| panic!("Voice cancellation lock poisoned"))
    }

    pub fn interrupt(&self) {
        self.current().cancel();
    }

    pub(crate) fn playing(&self) -> Option<Arc<PlaybackControl>> {
        self.status.has_changed().ok()?;
        match &*self.status.borrow() {
            Status::Playing(_, playback) => Some(Arc::clone(playback)),
            _ => None,
        }
    }

    pub fn sample(&self) -> Option<VoiceSample> {
        // A closed watch channel retains its last sample on a service failure.
        self.status.has_changed().ok()?;
        match *self.status.borrow() {
            Status::Playing(sample, _) => sample,
            _ => None,
        }
    }

    #[cfg(feature = "brp")]
    pub fn state(&self) -> &'static str {
        match *self.status.borrow() {
            Status::Starting => "starting",
            Status::Ready => "ready",
            Status::Synthesizing => "synthesizing",
            Status::Playing(_, ref playback) if playback.ducked() => "ducked",
            Status::Playing(..) => "playing",
        }
    }

    pub fn reserve_idle(&self, cancel: &CancellationToken) -> Option<CancellationToken> {
        if matches!(
            *self.status.borrow(),
            Status::Synthesizing | Status::Playing(..)
        ) {
            return None;
        }
        Some(self.reserve(cancel))
    }

    pub fn reserve(&self, cancel: &CancellationToken) -> CancellationToken {
        let replaced = CancellationToken::new();
        let mut current = self.current();
        if cancel.is_cancelled() {
            replaced.cancel();
        } else {
            std::mem::replace(&mut *current, replaced.clone()).cancel();
        }
        replaced
    }

    #[cfg(feature = "brp")]
    pub fn preview(&self, utterance: Utterance) -> std::result::Result<(), String> {
        if matches!(*self.status.borrow(), Status::Starting) {
            return Err("助手语音仍在加载".to_owned());
        }
        let cancel = CancellationToken::new();
        self.sender
            .send(Request {
                session: None,
                utterance,
                report: Box::new(|_| {}),
                replaced: self.reserve(&cancel),
                cancel,
                result: None,
            })
            .map_err(|_| "助手语音已关闭".to_owned())
    }

    pub async fn speak(
        &self,
        session: SessionId,
        utterance: Utterance,
        report: ReportSpeech,
        cancel: CancellationToken,
        replaced: CancellationToken,
    ) -> std::result::Result<Progress, &'static str> {
        const CLOSED: &str = "助手语音服务已关闭。";
        let mut status = self.status.clone();
        tokio::select! {
            biased;
            () = replaced.cancelled() => return Ok(Progress::interrupted(0)),
            () = cancel.cancelled() => return Ok(Progress::interrupted(0)),
            ready = status.wait_for(|s| !matches!(s, Status::Starting)) => drop(ready.map_err(|_| CLOSED)?),
        }
        let (result, progress) = oneshot::channel();
        self.sender
            .send(Request {
                session: Some(session),
                utterance,
                report,
                replaced,
                cancel,
                result: Some(result),
            })
            .map_err(|_| CLOSED)?;
        progress.await.map_err(|_| CLOSED)
    }
}

impl Service {
    pub fn model(&self) -> VoiceModel {
        self.model
    }
    pub async fn run(mut self, shutdown: CancellationToken) -> Result<()> {
        let _com = winsafe::CoInitializeEx(winsafe::co::COINIT::MULTITHREADED)?;
        let (ready, started) = oneshot::channel();
        let (queue, requests) = mpsc::unbounded_channel();
        let root = self.root.clone();
        let worker = tokio::task::spawn_blocking(move || {
            inference::run(&root, requests, ready).map_err(|e| e.to_string())
        });
        let outcome = tokio::select! {
            biased;
            () = shutdown.cancelled() => Ok(()),
            startup = started => match startup {
                Ok(()) => {
                    debug!(model = ?self.model, "Candle 与 cuBLAS 助手语音模型和音色已就绪");
                    self.handle(&queue, shutdown).await
                }
                Err(_) => Err("助手语音模型未完成加载".into()),
            }
        };
        // Closing the last sender wakes the model thread. The player has
        // already dropped its receiver, so an interrupted write cannot block it.
        drop(queue);
        worker.await??;
        outcome
    }

    async fn handle(
        &mut self,
        queue: &mpsc::UnboundedSender<inference::Job>,
        shutdown: CancellationToken,
    ) -> Result<()> {
        self.status.send_replace(Status::Ready);
        loop {
            let request = tokio::select! {
                biased;
                () = shutdown.cancelled() => return Ok(()),
                next = self.requests.recv() => next.ok_or("助手语音请求通道异常关闭")?,
            };
            let session = request.session;
            let utterance = request.utterance;
            info!(
                ?session,
                characters = utterance.characters(),
                "开始助手语音表达"
            );
            self.status.send_replace(Status::Synthesizing);
            let mut playback = playback::Playback::new(request.report);
            let progress = tokio::select! {
                biased;
                () = shutdown.cancelled() => playback.interrupt()?,
                () = request.replaced.cancelled() => playback.interrupt()?,
                () = request.cancel.cancelled() => playback.interrupt()?,
                result = async {
                    let frames = inference::submit(queue, &utterance.body)?;
                    playback.play(frames, &utterance, &self.status, &request.replaced).await
                } => result?,
            };
            self.status.send_replace(Status::Ready);
            info!(
                ?session,
                played_characters = progress.characters,
                interrupted = progress.interrupted,
                "助手语音表达结束"
            );
            if let Some(result) = request.result
                && result.send(progress).is_err()
            {
                debug!(?session, "助手语音的来源请求已结束");
            }
        }
    }
}
