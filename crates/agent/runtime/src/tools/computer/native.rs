use super::{
    Execution, SessionDesktop,
    capture::{Frame, Geometry},
};
use agentelier_agent_desktop::{Bounds, DesktopError, DesktopResult, ScreenCapture};
use rhai::{
    Array, Dynamic, Engine, EvalAltResult, ImmutableString, Map, NativeCallContext, Position,
};
use std::sync::{Arc, atomic::Ordering};
use uuid::Uuid;

pub(super) type ScriptResult<T> = Result<T, Box<EvalAltResult>>;

pub(super) fn register(engine: &mut Engine) {
    engine
        .register_fn("windows", windows)
        .register_fn("activate", activate)
        .register_fn("capture_desktop", capture_desktop)
        .register_fn("capture_window", capture_window)
        .register_fn("screen_at", screen_at)
        .register_fn("window_at", window_at);
}

pub(super) fn with_run<T>(
    ctx: NativeCallContext<'_>,
    action: impl FnOnce(&Execution) -> DesktopResult<T>,
) -> ScriptResult<T> {
    let tag = ctx
        .tag()
        .and_then(|tag| tag.read_lock::<Arc<Execution>>())
        .unwrap_or_else(|| panic!("Desktop call has no execution context"));
    if tag.interruption().is_some() {
        return Err(EvalAltResult::ErrorTerminated(Dynamic::UNIT, Position::NONE).into());
    }
    tag.native_steps.fetch_add(1, Ordering::Relaxed);
    let result = action(&tag);
    if tag.interruption().is_some() {
        return Err(EvalAltResult::ErrorTerminated(Dynamic::UNIT, Position::NONE).into());
    }
    result.map_err(|error| {
        EvalAltResult::ErrorRuntime(
            Dynamic::from_map(Map::from_iter([
                ("code".into(), Dynamic::from(error.code)),
                ("message".into(), Dynamic::from(error.message)),
            ])),
            Position::NONE,
        )
        .into()
    })
}

pub(super) fn window_id(id: &str) -> DesktopResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| {
        DesktopError::new(
            "window_unavailable",
            "Use a window ID returned by windows().",
        )
    })
}

pub(super) fn bounds(value: Bounds) -> Dynamic {
    Dynamic::from_map(Map::from_iter([
        ("x".into(), Dynamic::from(i64::from(value.left))),
        ("y".into(), Dynamic::from(i64::from(value.top))),
        (
            "width".into(),
            Dynamic::from(i64::from(value.right) - i64::from(value.left)),
        ),
        (
            "height".into(),
            Dynamic::from(i64::from(value.bottom) - i64::from(value.top)),
        ),
    ]))
}

fn windows(ctx: NativeCallContext<'_>) -> ScriptResult<Array> {
    with_run(ctx, |run| {
        let rows = run.desktop().windows.list()?;
        Ok(rows
            .into_iter()
            .map(|window| {
                Dynamic::from_map(Map::from_iter([
                    ("id".into(), Dynamic::from(window.id.to_string())),
                    ("title".into(), Dynamic::from(window.title)),
                    ("bounds".into(), bounds(window.bounds)),
                    ("foreground".into(), Dynamic::from(window.foreground)),
                    ("minimized".into(), Dynamic::from(window.minimized)),
                ]))
            })
            .collect())
    })
}

fn activate(ctx: NativeCallContext<'_>, id: ImmutableString) -> ScriptResult<bool> {
    with_run(ctx, |run| {
        run.desktop()
            .windows
            .activate(window_id(&id)?, || run.interruption().is_some())
    })
}

fn capture_desktop(ctx: NativeCallContext<'_>) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        scan(run, agentelier_agent_desktop::capture_desktop()?)
    })
}

fn capture_window(ctx: NativeCallContext<'_>, id: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let capture = run.desktop().windows.capture_window(window_id(&id)?)?;
        scan(run, capture)
    })
}

fn screen_at(ctx: NativeCallContext<'_>, x: i64, y: i64) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let desktop = run.desktop();
        last_capture(&desktop)?
            .screen_at(&desktop.windows, x, y)
            .map(point)
    })
}

fn window_at(ctx: NativeCallContext<'_>, id: ImmutableString, x: i64, y: i64) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let desktop = run.desktop();
        last_capture(&desktop)?
            .window_at(&desktop.windows, window_id(&id)?, x, y)
            .map(point)
    })
}

fn last_capture(desktop: &SessionDesktop) -> DesktopResult<&Geometry> {
    desktop.last_capture.as_ref().ok_or_else(|| {
        DesktopError::new(
            "screenshot_unavailable",
            "Take a screenshot before using image coordinates.",
        )
    })
}

pub(super) fn point((x, y): (i64, i64)) -> Map {
    Map::from_iter([
        ("x".into(), Dynamic::from(x)),
        ("y".into(), Dynamic::from(y)),
    ])
}

fn scan(run: &Execution, capture: ScreenCapture) -> DesktopResult<Map> {
    let frame = Frame::encode(capture, run.native_steps.load(Ordering::Relaxed))?;
    let information = frame.information();
    *run.frame() = Some(frame);
    Ok(information)
}
