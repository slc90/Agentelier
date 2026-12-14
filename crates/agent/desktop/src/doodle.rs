use crate::{DesktopError, DesktopResult, WindowIdentity, window::physical_pixels};
use serde::Deserialize;
use std::{
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};
use uuid::Uuid;

mod native;
mod paint;
mod stage;

#[cfg(feature = "brp")]
pub use stage::{LayerState, Snapshot};

#[derive(Deserialize)]
#[cfg_attr(feature = "brp", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Rect([i32; 4]),
    Circle([i32; 3]),
    Arrow([i32; 4]),
    Highlight([i32; 4]),
    Line(Vec<[i32; 2]>),
    Text { at: [i32; 2], value: String },
    Spotlight([i32; 4]),
    Ripple([i32; 2]),
}

#[derive(Clone, Copy, Deserialize)]
#[cfg_attr(feature = "brp", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Ink {
    Rose,
    Mint,
    Violet,
    Gold,
    Blue,
}

pub struct Mark {
    pub shape: Shape,
    pub color: Option<Ink>,
    pub ms: Option<u32>,
    pub window: Option<WindowIdentity>,
    pub part: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Source {
    pub session: Uuid,
    pub turn: Uuid,
}

type Request = Box<dyn FnOnce(&mut stage::Stage) + Send>;
#[derive(Clone, Copy)]
pub enum DoodleCue {
    Drawing,
    Expectant,
}

type Attention = Arc<Mutex<Option<(Uuid, DoodleCue)>>>;

#[derive(Default)]
pub struct Doodles {
    worker: OnceLock<Worker>,
    attention: Attention,
}

struct Worker {
    sender: Option<mpsc::Sender<Request>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn start(attention: Attention) -> Self {
        let (sender, receiver) = mpsc::channel::<Request>();
        let thread = thread::Builder::new()
            .name("agentelier-doodle".into())
            .spawn(move || {
                physical_pixels(|| {
                    tracing::debug!("桌面涂鸦线程已启动");
                    let mut stage = stage::Stage::default();
                    loop {
                        let next = if stage.empty() {
                            receiver
                                .recv()
                                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                        } else {
                            const FRAME: Duration = Duration::from_millis(16);
                            receiver.recv_timeout(FRAME)
                        };
                        match next {
                            Ok(request) => request(&mut stage),
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                        stage.refresh();
                        *attention
                            .lock()
                            .unwrap_or_else(|_| panic!("Doodle attention poisoned")) =
                            stage.attention();
                    }
                    drop(stage);
                    tracing::debug!("桌面涂鸦线程已退出");
                })
            })
            .unwrap_or_else(|error| panic!("Cannot start desktop doodles: {error}"));
        Self {
            sender: Some(sender),
            thread: Some(thread),
        }
    }

    fn send(&self, request: impl FnOnce(&mut stage::Stage) + Send + 'static) {
        self.sender
            .as_ref()
            .unwrap_or_else(|| panic!("Doodle worker is closed"))
            .send(Box::new(request))
            .unwrap_or_else(|_| panic!("Doodle worker disconnected"));
    }

    fn call<T: Send + 'static>(
        &self,
        request: impl FnOnce(&mut stage::Stage) -> T + Send + 'static,
    ) -> T {
        let (sender, receiver) = mpsc::sync_channel(1);
        self.send(move |stage| drop(sender.send(request(stage))));
        receiver
            .recv()
            .unwrap_or_else(|_| panic!("Doodle worker did not answer"))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.sender.take());
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .unwrap_or_else(|_| panic!("Doodle worker failed"));
        }
    }
}

impl Doodles {
    pub fn show(&self, source: Source, mark: Mark) -> DesktopResult<()> {
        self.worker
            .get_or_init(|| Worker::start(Arc::clone(&self.attention)))
            .call(move |stage| stage.show(source, mark))
    }

    pub fn clear(&self, session: Option<Uuid>) -> usize {
        self.worker
            .get()
            .map_or(0, |worker| worker.call(move |stage| stage.clear(session)))
    }

    pub fn speaking(&self, source: Source, part: usize) {
        if let Some(worker) = self.worker.get() {
            worker.send(move |stage| stage.speaking(source, part));
        }
    }

    pub fn finished(&self, source: Source, interrupted: bool) {
        if let Some(worker) = self.worker.get() {
            worker.send(move |stage| stage.finished(source, interrupted));
        }
    }

    pub fn cue(&self, session: Option<Uuid>) -> Option<DoodleCue> {
        self.attention
            .lock()
            .unwrap_or_else(|_| panic!("Doodle attention poisoned"))
            .filter(|(owner, _)| *owner == session.unwrap_or_default())
            .map(|(_, cue)| cue)
    }

    #[cfg(feature = "brp")]
    pub fn state(&self) -> Vec<LayerState> {
        self.worker
            .get()
            .map_or_else(Vec::new, |worker| worker.call(|stage| stage.state()))
    }

    #[cfg(feature = "brp")]
    pub fn snapshot(&self) -> DesktopResult<Snapshot> {
        self.worker
            .get()
            .ok_or_else(|| invalid("No visible doodles."))?
            .call(|stage| stage.snapshot())
    }
}

fn invalid(message: impl Into<String>) -> DesktopError {
    DesktopError::new("invalid_doodle", message)
}

fn unavailable(message: impl Into<String>) -> DesktopError {
    DesktopError::new("doodle_unavailable", message)
}
