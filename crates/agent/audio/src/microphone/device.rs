use super::{BITS, MONO, RATE, Result};
use wasapi::{
    AudioClient, AudioClientProperties, DeviceEnumerator, Direction, SampleType, StreamCategory,
    StreamMode, WaveFormat,
};
use windows::Win32::Media::{
    Audio::AUDIO_EFFECT_STATE_ON, KernelStreaming::AUDIO_EFFECT_TYPE_ACOUSTIC_ECHO_CANCELLATION,
};

const BUFFER_PERIODS: i64 = 6;

pub(super) fn open(allow_echo: bool) -> Result<(AudioClient, Option<String>)> {
    if allow_echo {
        match with_echo() {
            Ok(Some((client, endpoint))) => {
                tracing::debug!("麦克风已关联默认扬声器并启用回声消除");
                return Ok((client, Some(endpoint)));
            }
            Ok(None) => tracing::warn!("麦克风未启用回声消除，助手播音期间暂停收音"),
            Err(error) => tracing::warn!(%error, "回声消除不可用，助手播音期间暂停收音"),
        }
    }
    Ok((initialize(false)?, None))
}

fn initialize(communications: bool) -> Result<AudioClient> {
    let device = DeviceEnumerator::new()?.get_default_device(Direction::Capture)?;
    let mut client = device.get_iaudioclient()?;
    if communications {
        client.set_properties(
            AudioClientProperties::new().set_category(StreamCategory::Communications),
        )?;
    }
    let (period, _) = client.get_device_period()?;
    let format = WaveFormat::new(BITS, BITS, SampleType::Int, RATE, MONO, None);
    client.initialize_client(
        &format,
        Direction::Capture,
        StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: period * BUFFER_PERIODS,
        },
        None,
    )?;
    Ok(client)
}

pub(super) fn with_echo() -> Result<Option<(AudioClient, String)>> {
    let client = initialize(true)?;
    if !client.is_aec_supported()? {
        return Ok(None);
    }
    let endpoint = DeviceEnumerator::new()?
        .get_default_device(Direction::Render)?
        .get_id()?;
    client
        .get_aec_control()?
        .set_echo_cancellation_render_endpoint(Some(endpoint.clone()))?;
    let effects = client.get_audio_effects_manager()?.get_audio_effects()?;
    let active = effects.is_some_and(|effects| {
        effects.iter().any(|effect| {
            effect.id == AUDIO_EFFECT_TYPE_ACOUSTIC_ECHO_CANCELLATION
                && effect.state == AUDIO_EFFECT_STATE_ON
        })
    });
    Ok(active.then_some((client, endpoint)))
}
