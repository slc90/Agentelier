use super::{Session, SessionId, SessionStore, TaskOrigin, attachments::ATTACHMENTS};
use agentelier_agent_records::{read_record, temporary_record, temporary_write};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fmt,
    fs::{self, File},
    io::{self, Cursor, Write},
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
    time::Duration,
};
use symphonia::core::{
    audio::{AudioBufferRef, SampleBuffer},
    codecs::{CODEC_TYPE_FLAC, CODEC_TYPE_MP3, DecoderOptions},
    errors::Error as DecodeError,
    formats::FormatOptions,
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(transparent)]
pub struct ArtifactId(Uuid);

impl ArtifactId {
    pub(super) fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl fmt::Display for ArtifactId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "art_{}", self.0.simple())
    }
}

impl FromStr for ArtifactId {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        value
            .strip_prefix("art_")
            .and_then(|id| Uuid::try_parse(id).ok())
            .map(Self)
            .ok_or("无效的产物标识")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionImageSource {
    Artifact { id: ArtifactId },
    Attachment { key: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct SessionImage {
    pub session: SessionId,
    pub source: SessionImageSource,
}

impl SessionImage {
    pub fn export(&self, store: &SessionStore, target: &Path) -> io::Result<()> {
        export_original(self.open(store)?, target)
    }

    pub fn open(&self, store: &SessionStore) -> io::Result<File> {
        match &self.source {
            SessionImageSource::Artifact { id } => {
                let artifact = store.artifact(self.session, *id)?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "来源会话中没有该图片产物。")
                })?;
                if !matches!(artifact.media, ArtifactMedia::Image { .. }) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "来源产物不是图片。",
                    ));
                }
                store.open_artifact(self.session, *id)
            }
            SessionImageSource::Attachment { key } => {
                store.open_attachment(self.session, key)?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "来源会话中没有该图片附件。")
                })
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    Jpeg,
    Png,
    Webp,
    Gif,
    Bmp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioFormat {
    Wav,
    Mp3,
    Flac,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactMedia {
    Image {
        format: ImageFormat,
    },
    Audio {
        format: AudioFormat,
        duration: Duration,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Artifact {
    pub id: ArtifactId,
    pub origin: TaskOrigin,
    pub media: ArtifactMedia,
    pub name: Option<String>,
    #[serde(default)]
    pub sticker: bool,
}

impl Artifact {
    pub fn marker(&self) -> String {
        format!("::artifact[{}]", self.id)
    }
}

impl Session {
    pub fn artifact(&self, id: ArtifactId) -> Option<&Artifact> {
        self.artifacts.get(&id)
    }

    pub fn record_artifact(&mut self, artifact: Artifact) {
        assert_eq!(
            self.id, artifact.origin.session,
            "Artifact belongs to another session"
        );
        Arc::make_mut(&mut self.artifacts).insert(artifact.id, artifact);
    }
}

impl SessionStore {
    pub fn submit_artifact(
        &self,
        origin: TaskOrigin,
        name: Option<String>,
        bytes: Vec<u8>,
        sticker: bool,
    ) -> io::Result<Artifact> {
        let bytes: Arc<[u8]> = bytes.into();
        let artifact = Artifact {
            id: ArtifactId::new(),
            origin,
            media: inspect(&bytes)?,
            sticker,
            name: name.filter(|name| !name.trim().is_empty()),
        };
        let _guard = self.lock();
        let _session = self.base_for_write(artifact.origin.session)?;
        let directory = artifact_directory(self, artifact.origin.session);
        fs::create_dir_all(&directory)?;
        let catalog = temporary_record(&directory, &artifact)?;
        let original = directory.join(format!("{}.original", artifact.id));
        temporary_write(&directory, |file| file.write_all(&bytes))?
            .persist_noclobber(&original)
            .map_err(|error| error.error)?;
        if let Err(error) =
            catalog.persist_noclobber(directory.join(format!("{}.json", artifact.id)))
        {
            return match fs::remove_file(original) {
                Ok(()) => Err(error.error),
                Err(cleanup) => Err(io::Error::other(format!(
                    "{}（清理未发布原件失败：{cleanup}）",
                    error.error
                ))),
            };
        }
        Ok(artifact)
    }

    pub fn artifact(&self, session: SessionId, id: ArtifactId) -> io::Result<Option<Artifact>> {
        let _guard = self.lock();
        self.read_artifact(session, id)
    }

    pub fn open_artifact(&self, session: SessionId, id: ArtifactId) -> io::Result<File> {
        let _guard = self.lock();
        self.read_artifact(session, id)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "会话产物不存在。"))?;
        File::open(artifact_directory(self, session).join(format!("{id}.original")))
    }

    pub fn export_artifact(
        &self,
        session: SessionId,
        id: ArtifactId,
        target: &Path,
    ) -> io::Result<()> {
        let original = self
            .open_artifact(session, id)
            .map_err(|error| io::Error::new(error.kind(), format!("无法读取产物原件：{error}")))?;
        export_original(original, target)
    }

    pub fn artifact_waveform(&self, artifact: &Artifact, bars: usize) -> io::Result<Vec<f32>> {
        let ArtifactMedia::Audio { duration, .. } = artifact.media else {
            panic!(
                "Cannot calculate a waveform for image artifact {}",
                artifact.id
            );
        };
        let input = self.open_artifact(artifact.origin.session, artifact.id)?;
        waveform(input, duration, bars)
    }

    pub(super) fn artifacts(
        &self,
        session: SessionId,
    ) -> io::Result<HashMap<ArtifactId, Artifact>> {
        let entries = match fs::read_dir(artifact_directory(self, session)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
            result => result?,
        };
        let mut artifacts = HashMap::new();
        for entry in entries {
            let entry = entry?;
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|id| id.parse().ok())
                && let Some(artifact) = self.read_artifact(session, id)?
            {
                artifacts.insert(id, artifact);
            }
        }
        Ok(artifacts)
    }

    fn read_artifact(&self, session: SessionId, id: ArtifactId) -> io::Result<Option<Artifact>> {
        if !self.base_path(session).try_exists()? {
            return Ok(None);
        }
        let path = artifact_directory(self, session).join(format!("{id}.json"));
        let artifact: Artifact = match read_record(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        if artifact.id != id || artifact.origin.session != session {
            return Err(invalid("会话产物记录与请求的标识不符。"));
        }
        Ok(Some(artifact))
    }
}

fn artifact_directory(store: &SessionStore, session: SessionId) -> PathBuf {
    store
        .session_dir(session)
        .join(ATTACHMENTS)
        .join("artifacts")
}

pub(super) fn waveform(
    input: impl MediaSource + 'static,
    duration: Duration,
    bars: usize,
) -> io::Result<Vec<f32>> {
    assert!(bars > 0, "Waveform requires at least one bar");
    let mut peaks = vec![0.0_f32; bars];
    let bars_per_second = bars as f64 / duration.as_secs_f64();
    decode_audio(input, |audio, start| {
        let rate = f64::from(audio.spec().rate);
        let channels = audio.spec().channels.count();
        let mut samples = SampleBuffer::<f32>::new(audio.capacity() as u64, *audio.spec());
        samples.copy_interleaved_ref(audio);
        for (frame, samples) in samples.samples().chunks_exact(channels).enumerate() {
            let time = start + frame as f64 / rate;
            let bar = ((time * bars_per_second) as usize).min(bars - 1);
            for sample in samples {
                peaks[bar] = peaks[bar].max(sample.abs().min(1.0));
            }
        }
        Ok(())
    })?;
    Ok(peaks)
}

fn inspect(bytes: &Arc<[u8]>) -> io::Result<ArtifactMedia> {
    if let Ok(format) = image::guess_format(bytes) {
        let media_format = match format {
            image::ImageFormat::Jpeg => ImageFormat::Jpeg,
            image::ImageFormat::Png => ImageFormat::Png,
            image::ImageFormat::WebP => ImageFormat::Webp,
            image::ImageFormat::Gif => ImageFormat::Gif,
            image::ImageFormat::Bmp => ImageFormat::Bmp,
            _ => return Err(invalid("不支持该图片格式。")),
        };
        image::load_from_memory_with_format(bytes, format).map_err(invalid)?;
        return Ok(ArtifactMedia::Image {
            format: media_format,
        });
    }
    decode_audio(Cursor::new(Arc::clone(bytes)), |_, _| Ok(()))
}

pub(super) fn decode_audio(
    mut source: impl MediaSource + 'static,
    mut samples: impl FnMut(AudioBufferRef<'_>, f64) -> io::Result<()>,
) -> io::Result<ArtifactMedia> {
    let mut header = [0; 12];
    source
        .read_exact(&mut header)
        .map_err(|error| invalid(format!("无法读取媒体格式：{error}")))?;
    source.rewind()?;
    let wav = header.starts_with(b"RIFF") && &header[8..12] == b"WAVE";
    let input = MediaSourceStream::new(Box::new(source), Default::default());
    let mut reader = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            input,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|error| invalid(format!("无法识别媒体格式：{error}")))?
        .format;
    let track = reader
        .default_track()
        .ok_or_else(|| invalid("音频没有可解码的轨道。"))?;
    let format = match track.codec_params.codec {
        _ if wav => AudioFormat::Wav,
        CODEC_TYPE_MP3 => AudioFormat::Mp3,
        CODEC_TYPE_FLAC => AudioFormat::Flac,
        _ => return Err(invalid("不支持该音频格式。")),
    };
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(invalid)?;
    let mut seconds = 0.0;
    loop {
        let packet = match reader.next_packet() {
            Err(DecodeError::IoError(error)) if error.kind() == io::ErrorKind::UnexpectedEof => {
                break;
            }
            result => result.map_err(invalid)?,
        };
        if packet.track_id() == track_id {
            let decoded = decoder.decode(&packet).map_err(invalid)?;
            if decoded.spec().rate == 0 || decoded.spec().channels.count() == 0 {
                return Err(invalid("音频采样率或声道数无效。"));
            }
            let span = decoded.frames() as f64 / f64::from(decoded.spec().rate);
            samples(decoded, seconds)?;
            seconds += span;
        }
    }
    if seconds <= 0.0 {
        return Err(invalid("音频没有可播放的采样。"));
    }
    let duration = Duration::try_from_secs_f64(seconds).map_err(invalid)?;
    Ok(ArtifactMedia::Audio { format, duration })
}

fn invalid(reason: impl fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_string())
}

fn export_original(mut original: File, target: &Path) -> io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "保存路径没有目标目录。"))?;
    temporary_write(parent, |file| io::copy(&mut original, file).map(|_| ()))?
        .persist(target)
        .map_err(|error| error.error)?;
    Ok(())
}
