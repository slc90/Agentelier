use crate::voice::{Ducking, PlaybackControl, Voice};
mod device;
mod speaker;
use speaker::Filter;
use std::path::PathBuf;

use base64::{Engine, engine::general_purpose::STANDARD};
use earshot::{Detector, FRAME_SIZE};
use std::{
    collections::VecDeque,
    io::Cursor,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

const RATE: usize = 16_000;
const MONO: usize = 1;
const BITS: usize = i16::BITS as usize;
const FRAME_MS: usize = FRAME_SIZE * 1000 / RATE;
const PRE_ROLL: usize = 240 / FRAME_MS;
const ONSET: usize = 64 / FRAME_MS;
const MIN_SPEECH: usize = 128 / FRAME_MS;
const END_SILENCE: usize = 320 / FRAME_MS;
const POST_ROLL: usize = 80 / FRAME_MS;
const MAX_SAMPLES: usize = RATE * 60;
const ECHO_TAIL: Duration = Duration::from_millis(160);
const POLL: Duration = Duration::from_millis(5);
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub enum MicrophoneMode {
    Anyone,
    Enroll,
    Verify(Arc<[f32]>),
}

pub enum MicrophoneEvent {
    Filtered,
    Progress(String),
    Enrolled(Vec<f32>),
    Listening,
    Speaking,
    Playback,
    Message { wav: Arc<str>, seconds: f32 },
    Failed(String),
}

pub struct Microphone(mpsc::UnboundedReceiver<MicrophoneEvent>);

#[derive(Clone)]
struct Events {
    sender: mpsc::UnboundedSender<MicrophoneEvent>,
    wake: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Events {
    fn send(&self, event: MicrophoneEvent) -> Result<()> {
        self.sender.send(event)?;
        if !(self.wake)() {
            return Err("无法通知聊天窗口".into());
        }
        Ok(())
    }
}

impl Microphone {
    #[cfg(feature = "brp")]
    pub fn native_echo_cancellation() -> std::result::Result<bool, String> {
        thread::Builder::new()
            .name("agentelier-microphone-capabilities".to_owned())
            .spawn(|| {
                let _com = winsafe::CoInitializeEx(winsafe::co::COINIT::MULTITHREADED)
                    .map_err(|error| error.to_string())?;
                device::with_echo()
                    .map(|stream| stream.is_some())
                    .map_err(|error| error.to_string())
            })
            .map_err(|error| error.to_string())?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    pub fn open(
        voice: Option<Arc<Voice>>,
        mode: MicrophoneMode,
        directory: PathBuf,
        wake: impl Fn() -> bool + Sync + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::unbounded_channel();
        let sender = Events {
            sender,
            wake: Arc::new(wake),
        };
        thread::Builder::new()
            .name("agentelier-microphone".to_owned())
            .spawn(move || {
                if let Err(error) = capture(&sender, voice.as_deref(), mode, directory)
                    && !sender.sender.is_closed()
                    && sender
                        .send(MicrophoneEvent::Failed(error.to_string()))
                        .is_err()
                {
                    tracing::warn!("无法将麦克风错误发送到聊天窗口");
                }
            })?;
        Ok(Self(receiver))
    }

    pub fn poll(&mut self) -> Option<MicrophoneEvent> {
        match self.0.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::error::TryRecvError::Empty) => None,
            Err(mpsc::error::TryRecvError::Disconnected) => {
                Some(MicrophoneEvent::Failed("麦克风采集线程已退出".to_owned()))
            }
        }
    }
}

fn capture(
    sender: &Events,
    voice: Option<&Voice>,
    mode: MicrophoneMode,
    directory: PathBuf,
) -> Result<()> {
    let enrolling = matches!(mode, MicrophoneMode::Enroll);
    let filter = Filter::open(mode, directory, sender)?;
    let _com = winsafe::CoInitializeEx(winsafe::co::COINIT::MULTITHREADED)?;
    let (client, reference) = device::open(!enrolling && voice.is_some())?;
    let reader = client.get_audiocaptureclient()?;
    let mut bytes = vec![0; client.get_buffer_size()? as usize * size_of::<i16>()];
    let mut frame = [0i16; FRAME_SIZE];
    let mut filled = 0;
    let mut vad = Segmenter::default();
    let mut detector = Detector::default_boxed();
    let mut resume = None;
    if sender.sender.is_closed() {
        return Ok(());
    }
    client.start_stream()?;
    if enrolling {
        sender.send(MicrophoneEvent::Progress(
            "请本人单独说三句话，每句两到四秒，句间停顿一秒".to_owned(),
        ))?;
    } else {
        sender.send(MicrophoneEvent::Listening)?;
    }
    while !sender.sender.is_closed() {
        let playback = voice.and_then(Voice::playing);
        if playback
            .as_ref()
            .is_some_and(|current| !current.echo_matches(reference.as_deref()))
        {
            if resume.is_none() {
                sender.send(MicrophoneEvent::Playback)?;
                vad = Segmenter::default();
                detector.reset();
                filled = 0;
            }
            resume = Some(Instant::now() + ECHO_TAIL);
        } else if resume.is_some_and(|deadline| Instant::now() >= deadline) {
            resume = None;
            sender.send(MicrophoneEvent::Listening)?;
        }
        if reader.get_next_packet_size()? == Some(0) {
            thread::sleep(POLL);
            continue;
        }
        let (samples, _) = reader.read_from_device(&mut bytes)?;
        if resume.is_some() {
            continue;
        }
        for pair in bytes[..samples as usize * size_of::<i16>()]
            .as_chunks::<{ size_of::<i16>() }>()
            .0
        {
            frame[filled] = i16::from_le_bytes(*pair);
            filled += 1;
            if filled == FRAME_SIZE {
                let voiced = detector.predict(frame.as_slice()).is_voice();
                vad.push(&frame, voiced, sender, &filter, playback.as_ref())?;
                filled = 0;
            }
        }
    }
    client.stop_stream()?;
    Ok(())
}

#[derive(Default)]
struct Segmenter {
    recent: VecDeque<[i16; FRAME_SIZE]>,
    speech: Vec<i16>,
    voiced: usize,
    quiet: usize,
    ducking: Option<Ducking>,
}

impl Segmenter {
    fn push(
        &mut self,
        frame: &[i16; FRAME_SIZE],
        voice: bool,
        sender: &Events,
        filter: &Filter,
        playback: Option<&Arc<PlaybackControl>>,
    ) -> Result<()> {
        if self.speech.is_empty() {
            if self.recent.len() == PRE_ROLL + ONSET {
                self.recent.pop_front();
            }
            self.recent.push_back(*frame);
            self.voiced = if voice { self.voiced + 1 } else { 0 };
            if self.voiced < ONSET {
                return Ok(());
            }
            self.speech.extend(self.recent.drain(..).flatten());
            sender.send(MicrophoneEvent::Speaking)?;
        } else {
            self.speech.extend_from_slice(frame);
            if voice {
                self.voiced += 1;
                self.quiet = 0;
            } else {
                self.quiet += 1;
            }
        }
        if voice
            && let Some(playback) = playback
            && !sender.sender.is_closed()
        {
            if self
                .ducking
                .as_ref()
                .is_none_or(|active| !active.matches(playback))
            {
                self.ducking = Some(Ducking::begin(playback));
            }
            if self.voiced >= MIN_SPEECH
                && !filter.requires_verification()
                && let Some(ducking) = &self.ducking
            {
                ducking.interrupt();
            }
        }
        if self.quiet < END_SILENCE && self.speech.len() < MAX_SAMPLES {
            return Ok(());
        }
        let ducking = self.ducking.take();
        if self.voiced >= MIN_SPEECH {
            let trim = self.quiet.saturating_sub(POST_ROLL) * FRAME_SIZE;
            self.speech.truncate(self.speech.len() - trim);
            filter.submit(
                sender,
                std::mem::take(&mut self.speech),
                self.voiced * FRAME_SIZE,
                ducking,
            )?;
        }
        self.speech.clear();
        self.voiced = 0;
        self.quiet = 0;
        sender.send(MicrophoneEvent::Listening)?;
        Ok(())
    }
}

fn encode(samples: &[i16]) -> Result<Arc<str>> {
    let mut bytes = Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut bytes,
        hound::WavSpec {
            channels: MONO as u16,
            sample_rate: RATE as u32,
            bits_per_sample: BITS as u16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for &sample in samples {
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    Ok(STANDARD.encode(bytes.into_inner()).into())
}
