use super::{PlaybackControl, Progress, Result, Segment, Status, Utterance, VoiceSample};
use agentelier_agent_voice::Packet;
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, watch},
    time::sleep,
};
use tokio_util::sync::CancellationToken;
use wasapi::{
    AudioClient, AudioRenderClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat,
};

const SAMPLE_RATE: usize = 44_100;
const SAMPLE_BYTES: usize = size_of::<f32>();
const CODEC_FRAMES_PER_SECOND: usize = 15;
const MAX_FRAME_SAMPLES: usize = SAMPLE_RATE / CODEC_FRAMES_PER_SECOND;
const DEVICE_POLL: Duration = Duration::from_millis(5);
const BUFFER_PERIODS: i64 = 5;
const DUCKED_GAIN: f32 = 0.18;
const RAMP_SAMPLES: usize = SAMPLE_RATE * 15 / 1000;

pub(super) struct Playback {
    started: Instant,
    report: super::ReportSpeech,
    reported: Option<usize>,
    output: Option<Output>,
    written: usize,
    markers: Vec<(usize, usize)>,
    envelope: VecDeque<(usize, VoiceSample)>,
    low_pass: f32,
    loudness: f32,
    gain: f32,
}

struct Output {
    client: AudioClient,
    writer: AudioRenderClient,
    flags: Option<wasapi::BufferFlags>,
    control: Arc<PlaybackControl>,
}

impl Output {
    fn open(replaced: &CancellationToken) -> Result<Self> {
        let device = DeviceEnumerator::new()?.get_default_device(Direction::Render)?;
        let endpoint = match device.get_id() {
            Ok(id) => Some(id),
            Err(error) => {
                tracing::warn!(%error, "无法确认播音设备，本次播音期间暂停收音");
                None
            }
        };
        let mut client = device.get_iaudioclient()?;
        let (period, _) = client.get_device_period()?;
        const BITS: usize = SAMPLE_BYTES * u8::BITS as usize;
        const MONO: usize = 1;
        let format = WaveFormat::new(BITS, BITS, SampleType::Float, SAMPLE_RATE, MONO, None);
        client.initialize_client(
            &format,
            Direction::Render,
            StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: period * BUFFER_PERIODS,
            },
            None,
        )?;
        let writer = client.get_audiorenderclient()?;
        #[cfg(not(feature = "brp"))]
        let flags = None;
        #[cfg(feature = "brp")]
        let flags = if std::env::var_os("AGENTELIER_MUTE_AUDIO").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            tracing::info!("BRP 调试已将助手语音输出设为静音");
            Some(wasapi::BufferFlags {
                silent: true,
                ..Default::default()
            })
        } else {
            None
        };
        Ok(Self {
            client,
            writer,
            flags,
            control: Arc::new(PlaybackControl {
                endpoint,
                replaced: replaced.clone(),
                listeners: Default::default(),
            }),
        })
    }

    fn played(&self, written: usize) -> Result<usize> {
        let pending = self.client.get_current_padding()? as usize;
        written
            .checked_sub(pending)
            .ok_or_else(|| "语音设备报告的剩余帧数无效".into())
    }
}

impl Playback {
    pub(super) fn new(report: super::ReportSpeech) -> Self {
        Self {
            started: Instant::now(),
            report,
            reported: None,
            output: None,
            written: 0,
            markers: Vec::new(),
            envelope: VecDeque::new(),
            low_pass: 0.,
            loudness: 0.,
            gain: 1.,
        }
    }

    fn played_characters(&self, played: usize) -> usize {
        self.markers
            .iter()
            .rev()
            .find(|(sample, _)| *sample <= played)
            .map_or(0, |&(_, characters)| characters)
    }

    pub(super) async fn play(
        &mut self,
        mut stream: mpsc::Receiver<Packet>,
        utterance: &Utterance,
        status: &watch::Sender<Status>,
        replaced: &CancellationToken,
    ) -> Result<Progress> {
        let characters = utterance.characters();
        let mut last_spoken = 0;
        while let Packet::Audio(mut audio, spoken) = self.receive(&mut stream, status).await? {
            if audio.is_empty() || audio.len() > MAX_FRAME_SAMPLES * SAMPLE_BYTES {
                return Err("助手语音帧长度异常".into());
            }
            if spoken >= utterance.original_offsets.len() || spoken < last_spoken {
                return Err("助手语音时间标记无效".into());
            }
            if self.output.is_none() {
                tracing::debug!(
                    first_pcm_ms = self.started.elapsed().as_secs_f64() * 1_000.,
                    "已收到助手语音首块音频"
                );
                self.output = Some(Output::open(replaced)?);
            }
            // The header counts characters at the end of a packet. Use the preceding
            // boundary at its start, keeping trailing silence with the final segment.
            let offset = utterance.original_offsets[last_spoken].min(characters - 1);
            let index = utterance
                .segments
                .partition_point(|part| part.end <= offset);
            self.measure(&audio, &utterance.segments[index])?;
            self.write(&mut audio, status).await?;
            self.markers
                .push((self.written, utterance.original_offsets[spoken]));
            last_spoken = spoken;
        }
        while self.refresh(status)? {
            sleep(DEVICE_POLL).await;
        }
        let output = self.output.as_ref().ok_or("助手语音服务返回了空音频")?;
        output.client.stop_stream()?;
        Ok(Progress {
            characters,
            interrupted: false,
        })
    }

    async fn receive(
        &mut self,
        stream: &mut mpsc::Receiver<Packet>,
        status: &watch::Sender<Status>,
    ) -> Result<Packet> {
        let packet = loop {
            if !self.refresh(status)? {
                break stream.recv().await;
            }
            tokio::select! {
                next = stream.recv() => break next,
                () = sleep(DEVICE_POLL) => {}
            }
        };
        packet.ok_or_else(|| "助手语音流意外中断".into())
    }

    fn measure(&mut self, audio: &[u8], part: &Segment) -> Result<()> {
        const SAMPLES_PER_POSE: usize = SAMPLE_RATE / 60;
        const NOISE_FLOOR: f32 = 0.003;
        const OPEN_VOWEL: f32 = 0.16;
        const CROSSOVER_HZ: f32 = 1800.;
        const ACCENT_RELEASE: f32 = 0.13;
        let filter = 1. - (-std::f32::consts::TAU * CROSSOVER_HZ / SAMPLE_RATE as f32).exp();
        let mut end = self.written;
        let (samples, remainder) = audio.as_chunks::<SAMPLE_BYTES>();
        assert!(remainder.is_empty(), "Incomplete PCM sample");
        for window in samples.chunks(SAMPLES_PER_POSE) {
            let mut energy = 0.;
            let mut treble = 0.;
            for &bytes in window {
                let sample = f32::from_le_bytes(bytes);
                self.low_pass += filter * (sample - self.low_pass);
                energy += sample * sample;
                treble += (sample - self.low_pass).powi(2);
            }
            let rms = (energy / window.len() as f32).sqrt();
            if !rms.is_finite() {
                return Err("助手语音服务返回了无效音频样本".into());
            }
            let level = ((rms - NOISE_FLOOR) / (OPEN_VOWEL - NOISE_FLOOR)).clamp(0., 1.);
            let brightness = if level > 0. {
                (treble / energy).sqrt().min(1.)
            } else {
                0.
            };
            let accent = (level - self.loudness).max(0.);
            let seconds = window.len() as f32 / SAMPLE_RATE as f32;
            self.loudness = level.max(self.loudness * (-seconds / ACCENT_RELEASE).exp());
            end += window.len();
            self.envelope.push_back((
                end,
                VoiceSample {
                    mouth: level.sqrt(),
                    brightness,
                    accent,
                    emotion: part.emotion,
                    intensity: part.intensity,
                    emphasis: part.emphasis,
                },
            ));
        }
        Ok(())
    }

    fn refresh(&mut self, status: &watch::Sender<Status>) -> Result<bool> {
        let Some(output) = &self.output else {
            return Ok(false);
        };
        let played = output.played(self.written)?;
        let characters = self.played_characters(played);
        // Signal the first audible packet even before the first character boundary.
        if played > 0 && self.reported.is_none_or(|previous| characters > previous) {
            self.reported = Some(characters);
            (self.report)(characters);
        }
        while self.envelope.front().is_some_and(|&(end, _)| end <= played) {
            self.envelope.pop_front();
        }
        let buffered = played < self.written;
        let sample = buffered.then(|| {
            self.envelope
                .front()
                .unwrap_or_else(|| panic!("Missing voice sample at frame {played}"))
                .1
        });
        status.send_replace(Status::Playing(sample, Arc::clone(&output.control)));
        Ok(buffered)
    }

    async fn write(&mut self, mut audio: &mut [u8], status: &watch::Sender<Status>) -> Result<()> {
        while !audio.is_empty() {
            let output = self
                .output
                .as_ref()
                .unwrap_or_else(|| panic!("Missing voice audio client"));
            let available = output.client.get_available_space_in_frames()? as usize;
            if available == 0 {
                self.refresh(status)?;
                sleep(DEVICE_POLL).await;
                continue;
            }
            let bytes = audio.len().min(available * SAMPLE_BYTES);
            let (chunk, remaining) = audio.split_at_mut(bytes);
            let target = if output.control.ducked() {
                DUCKED_GAIN
            } else {
                1.
            };
            if target != 1. || self.gain != 1. {
                const STEP: f32 = (1. - DUCKED_GAIN) / RAMP_SAMPLES as f32;
                for sample in chunk.as_chunks_mut::<SAMPLE_BYTES>().0 {
                    self.gain += (target - self.gain).clamp(-STEP, STEP);
                    *sample = (f32::from_le_bytes(*sample) * self.gain).to_le_bytes();
                }
            }
            output.writer.write_to_device(chunk, output.flags)?;
            if self.written == 0 {
                status.send_replace(Status::Playing(None, Arc::clone(&output.control)));
                output.client.start_stream()?;
            }
            self.written += bytes / SAMPLE_BYTES;
            audio = remaining;
        }
        Ok(())
    }

    pub(super) fn interrupt(&mut self) -> Result<Progress> {
        let Some(output) = &self.output else {
            return Ok(Progress::interrupted(0));
        };
        // Stop before querying WASAPI. Queued frames are still counted until reset.
        output.client.stop_stream()?;
        let played = output.played(self.written)?;
        output.client.reset_stream()?;
        let characters = self.played_characters(played);
        Ok(Progress::interrupted(characters))
    }
}
