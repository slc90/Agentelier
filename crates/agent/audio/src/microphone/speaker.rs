use super::{Ducking, Events, MicrophoneEvent, MicrophoneMode, RATE, Result, encode};
use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};
use std::{
    path::PathBuf,
    sync::mpsc::{SyncSender, sync_channel},
    thread,
};

const MODEL: &str = "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
const ENROLLMENTS: usize = 3;
const MIN_ENROLL: usize = RATE * 3 / 2;
const MIN_VERIFY: usize = RATE / 2;
const WINDOW: usize = RATE * 4;
const MIN_COSINE: f32 = 0.45;
const UNIT_TOLERANCE: f32 = 0.001;
const QUEUE: usize = 3;

pub(super) struct Filter(Option<SyncSender<Segment>>);
struct Segment {
    samples: Vec<i16>,
    voiced: usize,
    ducking: Option<Ducking>,
}

impl Filter {
    pub(super) fn open(mode: MicrophoneMode, directory: PathBuf, events: &Events) -> Result<Self> {
        if matches!(mode, MicrophoneMode::Anyone) {
            return Ok(Self(None));
        }
        let path = directory.join(MODEL);
        if !path.is_file() {
            return Err(format!("缺少声纹模型 {}", path.display()).into());
        }
        let extractor = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
            model: Some(path.to_str().ok_or("声纹模型路径无效")?.to_owned()),
            ..Default::default()
        })
        .ok_or("无法加载声纹模型")?;
        if let MicrophoneMode::Verify(profile) = &mode
            && (profile.len() != extractor.dim() as usize
                || !profile.iter().all(|v| v.is_finite())
                || (dot(profile, profile) - 1.0).abs() > UNIT_TOLERANCE)
        {
            return Err("声纹与模型不匹配，请重新录入".into());
        }
        let (tx, rx) = sync_channel(QUEUE);
        let events = events.clone();
        thread::Builder::new()
            .name("agentelier-speaker".into())
            .spawn(move || {
                let mut profiles = Vec::new();
                for segment in rx {
                    if events.sender.is_closed() {
                        break;
                    }
                    match process(&extractor, &mode, &mut profiles, segment, &events) {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(error) => {
                            if !events.sender.is_closed()
                                && events
                                    .send(MicrophoneEvent::Failed(error.to_string()))
                                    .is_err()
                            {
                                tracing::warn!("无法通知声纹处理错误");
                            }
                            break;
                        }
                    }
                }
            })?;
        Ok(Self(Some(tx)))
    }

    pub(super) fn requires_verification(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn submit(
        &self,
        events: &Events,
        samples: Vec<i16>,
        voiced: usize,
        ducking: Option<Ducking>,
    ) -> Result<()> {
        match &self.0 {
            None => deliver(&samples, events),
            Some(queue) => queue
                .try_send(Segment {
                    samples,
                    voiced,
                    ducking,
                })
                .map_err(|_| "声纹处理不可用或积压，已停止收音".into()),
        }
    }
}

fn process(
    extractor: &SpeakerEmbeddingExtractor,
    mode: &MicrophoneMode,
    profiles: &mut Vec<Vec<f32>>,
    segment: Segment,
    events: &Events,
) -> Result<bool> {
    let Segment {
        samples,
        voiced,
        ducking,
    } = segment;
    match mode {
        MicrophoneMode::Anyone => unreachable!("Unfiltered audio never enters the speaker worker"),
        MicrophoneMode::Verify(profile) => {
            if voiced < MIN_VERIFY {
                events.send(MicrophoneEvent::Filtered)?;
                return Ok(false);
            }
            // Cover the final partial window with real samples rather than padding it with silence.
            for end in (0..samples.len())
                .step_by(WINDOW)
                .map(|start| (start + WINDOW).min(samples.len()))
            {
                if events.sender.is_closed() {
                    return Ok(true);
                }
                let embedding = extract(extractor, &samples[end.saturating_sub(WINDOW)..end])?;
                if dot(profile, &embedding) < MIN_COSINE {
                    events.send(MicrophoneEvent::Filtered)?;
                    return Ok(false);
                }
            }
            deliver(&samples, events)?;
            if let Some(ducking) = ducking {
                ducking.interrupt();
            }
        }
        MicrophoneMode::Enroll => {
            let hint = if voiced < MIN_ENROLL {
                "这段太短，请连续说两到四秒"
            } else {
                let vector = extract(extractor, &samples[..samples.len().min(WINDOW)])?;
                if profiles
                    .iter()
                    .any(|previous| dot(previous, &vector) < MIN_COSINE)
                {
                    "声音差异较大，请本人单独重说"
                } else {
                    profiles.push(vector);
                    if profiles.len() == ENROLLMENTS {
                        let mut sum = vec![0.; extractor.dim() as usize];
                        for vector in profiles.iter() {
                            for (total, value) in sum.iter_mut().zip(vector) {
                                *total += value;
                            }
                        }
                        events.send(MicrophoneEvent::Enrolled(normalize(sum)?))?;
                        return Ok(true);
                    }
                    "请换一句话继续"
                }
            };
            events.send(MicrophoneEvent::Progress(format!(
                "已录入 {}/{ENROLLMENTS} 段，{hint}",
                profiles.len()
            )))?;
        }
    }
    Ok(false)
}

fn deliver(samples: &[i16], events: &Events) -> Result<()> {
    events.send(MicrophoneEvent::Message {
        wav: encode(samples)?,
        seconds: samples.len() as f32 / RATE as f32,
    })
}

fn extract(extractor: &SpeakerEmbeddingExtractor, samples: &[i16]) -> Result<Vec<f32>> {
    let stream = extractor.create_stream().ok_or("无法创建声纹提取流")?;
    let scale = -(i16::MIN as f32);
    let audio: Vec<_> = samples
        .iter()
        .map(|&value| f32::from(value) / scale)
        .collect();
    stream.accept_waveform(RATE as i32, &audio);
    stream.input_finished();
    if !extractor.is_ready(&stream) {
        return Err("语音不足以提取声纹".into());
    }
    normalize(extractor.compute(&stream).ok_or("声纹提取失败")?)
}

fn normalize(mut vector: Vec<f32>) -> Result<Vec<f32>> {
    let length = dot(&vector, &vector).sqrt();
    if !length.is_finite() || length <= f32::EPSILON {
        return Err("无效声纹，请重新录入".into());
    }
    for value in &mut vector {
        *value /= length;
    }
    Ok(vector)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
