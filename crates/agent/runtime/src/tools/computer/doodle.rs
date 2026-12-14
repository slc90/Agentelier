use super::native::{ScriptResult, window_id, with_run};
use agentelier_agent_desktop::{
    DesktopError, DesktopResult,
    doodle::{Ink, Mark, Source},
};
use rhai::{Dynamic, Engine, Map, NativeCallContext};
use serde::{Deserialize, de::DeserializeOwned};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    window: Option<String>,
    color: Option<Ink>,
    ms: Option<u32>,
    part: Option<usize>,
}

pub(super) fn register(engine: &mut Engine) {
    engine
        .register_fn("doodle", |ctx: NativeCallContext<'_>, shape: Map| {
            draw(ctx, shape, Map::new())
        })
        .register_fn("doodle", draw)
        .register_fn("doodle_clear", clear);
}

fn parse<T: DeserializeOwned>(map: Map) -> DesktopResult<T> {
    rhai::serde::from_dynamic(&Dynamic::from_map(map))
        .map_err(|error| DesktopError::new("invalid_doodle", error.to_string()))
}

fn draw(ctx: NativeCallContext<'_>, shape: Map, options: Map) -> ScriptResult<&'static str> {
    with_run(ctx, |run| {
        let options: Options = parse(options)?;
        if let Some(part) = options.part {
            if !run.access.voice_enabled {
                return Err(DesktopError::new(
                    "voice_disabled",
                    "Omit part to draw immediately when speech is off.",
                ));
            }
            if !(1..=crate::tools::MAX_SPEECH_PARTS).contains(&part) {
                return Err(DesktopError::new(
                    "invalid_doodle",
                    "Use a 1-based speak part number within the speech limit.",
                ));
            }
        }
        let window = options
            .window
            .as_deref()
            .map(|id| run.desktop().windows.identity(window_id(id)?))
            .transpose()?;
        let mark = Mark {
            shape: parse(shape)?,
            window,
            color: options.color,
            ms: options.ms,
            part: options.part,
        };
        let source = Source {
            session: run.origin.session,
            turn: run.origin.turn,
        };
        run.ensure_running()?;
        run.access.doodles.show(source, mark)?;
        Ok(if options.part.is_some() {
            "queued for speech"
        } else {
            "drawing"
        })
    })
}

fn clear(ctx: NativeCallContext<'_>) -> ScriptResult<i64> {
    with_run(ctx, |run| {
        Ok(run.access.doodles.clear(Some(run.origin.session)) as i64)
    })
}
