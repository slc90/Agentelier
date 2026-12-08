use super::{coordinate, mouse_button, window_point};
use crate::tools::computer::{
    Execution,
    native::{ScriptResult, with_run},
};
use agentelier_agent_desktop::{DesktopError, DesktopResult, MouseButton, move_cursor};
use rhai::{Array, Engine, ImmutableString, NativeCallContext};
use std::time::Duration;

const DRAG_INTERVAL: Duration = Duration::from_millis(40);
const ENDPOINT_SETTLE: Duration = Duration::from_millis(16);

type Point = (i64, i64);

enum Coordinates<'a> {
    Screen,
    Window(&'a str),
}

pub(super) fn register(engine: &mut Engine) {
    engine
        .register_fn("drag", drag_screen)
        .register_fn("drag", drag_window)
        .register_fn("drag_path", path_screen)
        .register_fn("drag_path", path_window);
}

fn drag_screen(
    ctx: NativeCallContext<'_>,
    button: ImmutableString,
    x1: i64,
    y1: i64,
    x2: i64,
    y2: i64,
) -> ScriptResult<()> {
    with_run(ctx, |run| {
        drag(
            run,
            mouse_button(&button)?,
            Coordinates::Screen,
            &[(x1, y1), (x2, y2)],
            DRAG_INTERVAL,
        )
    })
}

fn drag_window(
    ctx: NativeCallContext<'_>,
    id: ImmutableString,
    button: ImmutableString,
    x1: i64,
    y1: i64,
    x2: i64,
    y2: i64,
) -> ScriptResult<()> {
    with_run(ctx, |run| {
        drag(
            run,
            mouse_button(&button)?,
            Coordinates::Window(&id),
            &[(x1, y1), (x2, y2)],
            DRAG_INTERVAL,
        )
    })
}

fn path_screen(
    ctx: NativeCallContext<'_>,
    button: ImmutableString,
    points: Array,
    interval_ms: i64,
) -> ScriptResult<()> {
    with_run(ctx, |run| {
        drag(
            run,
            mouse_button(&button)?,
            Coordinates::Screen,
            &path_points(points)?,
            interval(interval_ms)?,
        )
    })
}

fn path_window(
    ctx: NativeCallContext<'_>,
    id: ImmutableString,
    button: ImmutableString,
    points: Array,
    interval_ms: i64,
) -> ScriptResult<()> {
    with_run(ctx, |run| {
        drag(
            run,
            mouse_button(&button)?,
            Coordinates::Window(&id),
            &path_points(points)?,
            interval(interval_ms)?,
        )
    })
}

fn drag(
    run: &Execution,
    button: MouseButton,
    coordinates: Coordinates<'_>,
    points: &[Point],
    interval: Duration,
) -> DesktopResult<()> {
    let [start, rest @ ..] = points else {
        return Err(invalid_path());
    };
    if rest.is_empty() {
        return Err(invalid_path());
    }
    coordinates.move_to(run, *start)?;
    run.ensure_running()?;
    if !run.access.inputs().press(button)? {
        return Err(DesktopError::new(
            "input_already_held",
            "The drag button is already held.",
        ));
    }
    let motion = (|| {
        for &point in rest {
            run.pause(interval)?;
            coordinates.move_to(run, point)?;
        }
        run.pause(ENDPOINT_SETTLE)
    })();
    let released = run.access.inputs().release(button)?;
    assert!(released, "Drag button disappeared before release");
    motion
}

impl Coordinates<'_> {
    fn move_to(&self, run: &Execution, (x, y): Point) -> DesktopResult<()> {
        let (x, y) = match self {
            Self::Screen => (coordinate(x)?, coordinate(y)?),
            Self::Window(id) => window_point(run, id, x, y)?,
        };
        run.ensure_running()?;
        if move_cursor(x, y)? != (x, y) {
            return Err(DesktopError::new(
                "cursor_constrained",
                "Windows did not move the cursor to the requested drag point.",
            ));
        }
        Ok(())
    }
}

fn path_points(points: Array) -> DesktopResult<Vec<Point>> {
    points
        .into_iter()
        .map(|point| {
            let pair = point.try_cast::<Array>().ok_or_else(invalid_path)?;
            let [x, y] = pair.as_slice() else {
                return Err(invalid_path());
            };
            Ok((
                x.as_int().map_err(|_| invalid_path())?,
                y.as_int().map_err(|_| invalid_path())?,
            ))
        })
        .collect()
}

fn interval(ms: i64) -> DesktopResult<Duration> {
    u64::try_from(ms).map(Duration::from_millis).map_err(|_| {
        DesktopError::new(
            "invalid_drag_interval",
            "Use a non-negative interval in milliseconds.",
        )
    })
}

fn invalid_path() -> DesktopError {
    DesktopError::new(
        "invalid_drag_path",
        "Use at least two [x, y] points with integer coordinates.",
    )
}
