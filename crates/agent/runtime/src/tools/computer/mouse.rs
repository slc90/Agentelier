use super::{
    Execution,
    native::{ScriptResult, point, window_id, with_run},
};
use agentelier_agent_desktop::{self as desktop, DesktopError, DesktopResult, MouseButton};
use rhai::{Engine, ImmutableString, Map, NativeCallContext};

mod drag;

pub(super) fn register(engine: &mut Engine) {
    engine
        .register_fn("mouse_position", mouse_position)
        .register_fn("mouse_move", move_screen)
        .register_fn("mouse_move", move_window)
        .register_fn("mouse_down", mouse_down)
        .register_fn("mouse_up", mouse_up)
        .register_fn("click", click)
        .register_fn("double_click", double_click)
        .register_fn("scroll", scroll);
    drag::register(engine);
}

fn mouse_position(ctx: NativeCallContext<'_>) -> ScriptResult<Map> {
    with_run(ctx, |_| desktop::mouse_position().map(pointer))
}

fn move_screen(ctx: NativeCallContext<'_>, x: i64, y: i64) -> ScriptResult<Map> {
    with_run(ctx, |_| {
        desktop::move_cursor(coordinate(x)?, coordinate(y)?).map(pointer)
    })
}

fn move_window(
    ctx: NativeCallContext<'_>,
    id: ImmutableString,
    x: i64,
    y: i64,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let (x, y) = window_point(run, &id, x, y)?;
        run.ensure_running()?;
        desktop::move_cursor(x, y).map(pointer)
    })
}

fn window_point(run: &Execution, id: &str, x: i64, y: i64) -> DesktopResult<(i32, i32)> {
    let bounds = run.desktop().windows.bounds(window_id(id)?)?;
    let width = i64::from(bounds.right) - i64::from(bounds.left);
    let height = i64::from(bounds.bottom) - i64::from(bounds.top);
    if !(0..width).contains(&x) || !(0..height).contains(&y) {
        return Err(DesktopError::new(
            "point_outside_window",
            "Use a point within the complete window bounds.",
        ));
    }
    Ok((
        coordinate(i64::from(bounds.left) + x)?,
        coordinate(i64::from(bounds.top) + y)?,
    ))
}

fn pointer((x, y): (i32, i32)) -> Map {
    point((i64::from(x), i64::from(y)))
}

fn mouse_down(ctx: NativeCallContext<'_>, button: ImmutableString) -> ScriptResult<bool> {
    with_run(ctx, |run| run.access.inputs().press(mouse_button(&button)?))
}

fn mouse_up(ctx: NativeCallContext<'_>, button: ImmutableString) -> ScriptResult<bool> {
    with_run(ctx, |run| {
        run.access.inputs().release(mouse_button(&button)?)
    })
}

fn click(ctx: NativeCallContext<'_>, button: ImmutableString) -> ScriptResult<()> {
    with_run(ctx, |run| run.access.inputs().click(mouse_button(&button)?))
}

fn double_click(ctx: NativeCallContext<'_>, button: ImmutableString) -> ScriptResult<()> {
    with_run(ctx, |run| {
        let button = mouse_button(&button)?;
        run.access.inputs().click(button)?;
        run.pause(desktop::double_click_interval())?;
        run.access.inputs().click(button)
    })
}

fn scroll(ctx: NativeCallContext<'_>, horizontal: i64, vertical: i64) -> ScriptResult<()> {
    with_run(ctx, |_| {
        desktop::scroll(signed_input(horizontal)?, signed_input(vertical)?)
    })
}

pub(super) fn mouse_button(name: &str) -> DesktopResult<MouseButton> {
    match name {
        "left" => Ok(MouseButton::Left),
        "middle" => Ok(MouseButton::Middle),
        "right" => Ok(MouseButton::Right),
        _ => Err(DesktopError::new(
            "invalid_mouse_button",
            "Choose left, middle or right.",
        )),
    }
}

pub(super) fn coordinate(value: i64) -> DesktopResult<i32> {
    i32::try_from(value).map_err(|_| {
        DesktopError::new(
            "invalid_coordinate",
            "The coordinate is outside the Windows pixel range.",
        )
    })
}

fn signed_input(value: i64) -> DesktopResult<i32> {
    i32::try_from(value).map_err(|_| {
        DesktopError::new(
            "invalid_scroll_delta",
            "The wheel delta is outside the signed Windows input range.",
        )
    })
}
