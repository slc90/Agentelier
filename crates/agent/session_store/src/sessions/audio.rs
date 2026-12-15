use super::{
    ArtifactMedia, DocumentId,
    artifacts::{decode_audio, waveform},
};
use agentelier_agent_models::file_input::{AUDIO_RATE, MAX_AUDIO_URL_BYTES};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Cursor},
    panic::catch_unwind,
    sync::Arc,
    time::Duration,
};
use symphonia::core::audio::SampleBuffer;

const URL_PREFIX: &str = "data:audio/wav;base64,";
const MAX_PCM_BYTES: usize = (MAX_AUDIO_URL_BYTES - URL_PREFIX.len()) / 4 * 3;
const TOO_LONG: &str = "音频转为 WAV 后超出 32 MiB 输入上限，请截短音频";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserAudio {
    pub id: DocumentId,
    pub filename: String,
    pub duration: Duration,
    pub audio_url: Arc<str>,
    original: Arc<str>,
}

impl UserAudio {
    pub fn snapshot(id: DocumentId, filename: String, bytes: Vec<u8>) -> io::Result<Self> {
        let bytes: Arc<[u8]> = bytes.into();
        let (duration, audio_url) = catch_unwind(|| encode(Arc::clone(&bytes)))
            .map_err(|_| io::Error::other("解码器拒绝了损坏的音频数据"))??;
        Ok(Self {
            id,
            filename,
            duration,
            audio_url,
            original: STANDARD.encode(bytes).into(),
        })
    }

    pub fn original(&self) -> io::Result<Cursor<Vec<u8>>> {
        STANDARD
            .decode(self.original.as_bytes())
            .map(Cursor::new)
            .map_err(io::Error::other)
    }

    pub fn waveform(&self, bars: usize) -> io::Result<Vec<f32>> {
        waveform(self.original()?, self.duration, bars)
    }
}

fn encode(bytes: Arc<[u8]>) -> io::Result<(Duration, Arc<str>)> {
    let mut wav = Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut wav,
        hound::WavSpec {
            channels: 1,
            sample_rate: AUDIO_RATE,
            bits_per_sample: i16::BITS as u16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(io::Error::other)?;
    let mut input_rate = None;
    let mut filled = 0;
    let mut sum = 0.0;
    let media = decode_audio(Cursor::new(bytes), |audio, _| {
        let spec = *audio.spec();
        if input_rate
            .replace(spec.rate)
            .is_some_and(|rate| rate != spec.rate)
        {
            return Err(io::Error::other("音频采样率发生变化"));
        }
        let channels = spec.channels.count();
        let mut samples = SampleBuffer::<f32>::new(audio.frames() as u64, spec);
        samples.copy_interleaved_ref(audio);
        for frame in samples.samples().chunks_exact(channels) {
            let mono = frame.iter().sum::<f32>() / channels as f32;
            // Weight each input frame by its overlap with the output sample.
            // Keep fractional frames across packets, including for 44.1 kHz input.
            let mut available = AUDIO_RATE;
            while available > 0 {
                let weight = available.min(spec.rate - filled);
                available -= weight;
                filled += weight;
                sum += mono * weight as f32;
                if filled == spec.rate {
                    if writer.len() as usize >= MAX_PCM_BYTES / size_of::<i16>() {
                        return Err(io::Error::other(TOO_LONG));
                    }
                    let value = (sum / spec.rate as f32).clamp(-1.0, 1.0);
                    writer
                        .write_sample((value * f32::from(i16::MAX)).round() as i16)
                        .map_err(io::Error::other)?;
                    sum = 0.0;
                    filled = 0;
                }
            }
        }
        Ok(())
    })?;
    let ArtifactMedia::Audio { duration, .. } = media else {
        unreachable!("Audio decoder returned an image");
    };
    if writer.len() == 0 {
        return Err(io::Error::other("音频过短"));
    }
    writer.finalize().map_err(io::Error::other)?;
    if wav.get_ref().len() > MAX_PCM_BYTES {
        return Err(io::Error::other(TOO_LONG));
    }
    let mut url = String::from(URL_PREFIX);
    STANDARD.encode_string(wav.into_inner(), &mut url);
    Ok((duration, url.into()))
}
