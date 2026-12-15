use super::{
    Execution,
    capture::MAX_EDGE,
    mouse::{coordinate, mouse_button},
    native::{ScriptResult, last_capture, point, region, scan, with_run},
    uia::{hit_point, interrupted, parse, reference_id},
};
use agentelier_agent_desktop::{
    self as desktop, Bounds, DesktopError, DesktopResult, capture_region,
};
use rhai::{Dynamic, Engine, ImmutableString, Map, NativeCallContext};
use serde::Deserialize;
use std::time::{Duration, Instant};

pub(super) fn register(engine: &mut Engine) {
    engine
        .register_fn("wait_ms", pause)
        .register_fn("hover", hover)
        .register_fn("control_hover", control_hover)
        .register_fn("control_click", control_click)
        .register_fn("capture_control", capture_control)
        .register_fn("capture_zoom", zoom)
        .register_fn("control_at", control_at)
        .register_fn("control_pixel", control_pixel)
        .register_fn("image_at", image_at)
        .register_fn("pixel_color", pixel)
        .register_fn("wait_visual", wait_visual);
}

fn duration(ms: i64) -> DesktopResult<Duration> {
    u64::try_from(ms)
        .map(Duration::from_millis)
        .map_err(|_| DesktopError::new("invalid_duration", "Use nonnegative milliseconds."))
}

fn pause(ctx: NativeCallContext<'_>, ms: i64) -> ScriptResult<()> {
    with_run(ctx, |run| run.pause(duration(ms)?))
}

fn hover(ctx: NativeCallContext<'_>, x: i64, y: i64, ms: i64) -> ScriptResult<()> {
    with_run(ctx, |run| {
        let delay = duration(ms)?;
        desktop::move_cursor(coordinate(x)?, coordinate(y)?)?;
        run.pause(delay)
    })
}

fn move_to(run: &Execution, id: &str) -> DesktopResult<(i32, i32)> {
    let p = hit_point(run, id)?;
    run.ensure_running()?;
    if desktop::move_cursor(p.0, p.1)? != p {
        return Err(moved());
    }
    Ok(p)
}

fn moved() -> DesktopError {
    DesktopError::new(
        "uia_target_moved",
        "Recheck the target and pointer before clicking.",
    )
}

fn control_hover(ctx: NativeCallContext<'_>, id: ImmutableString, ms: i64) -> ScriptResult<()> {
    with_run(ctx, |run| {
        let delay = duration(ms)?;
        move_to(run, &id)?;
        run.pause(delay)
    })
}

fn control_click(
    ctx: NativeCallContext<'_>,
    id: ImmutableString,
    button: ImmutableString,
    count: i64,
) -> ScriptResult<()> {
    with_run(ctx, |run| {
        const DOUBLE_CLICK: i64 = 2;
        if !(1..=DOUBLE_CLICK).contains(&count) {
            return Err(DesktopError::new(
                "invalid_click_count",
                "Use 1 or 2 clicks.",
            ));
        }
        let button = mouse_button(&button)?;
        let p = move_to(run, &id)?;
        for i in 0..count {
            if i > 0 {
                run.pause(desktop::double_click_interval())?;
            }
            if hit_point(run, &id)? != p || desktop::mouse_position()? != p {
                return Err(moved());
            }
            run.ensure_running()?;
            run.access.inputs().click(button)?;
        }
        Ok(())
    })
}

fn bounds(run: &Execution, id: &str) -> DesktopResult<Bounds> {
    let node = run.automation(|a, _| a.properties(reference_id(id)?, interrupted(run)))?;
    let b = node.bounds;
    if node.offscreen || b.right <= b.left || b.bottom <= b.top {
        return Err(DesktopError::new(
            "uia_not_visible",
            "No visible control bounds.",
        ));
    }
    Ok(b)
}

fn capture_control(ctx: NativeCallContext<'_>, id: ImmutableString) -> ScriptResult<Map> {
    with_run(ctx, |run| scan(run, capture_region(bounds(run, &id)?)?))
}

fn zoom(
    ctx: NativeCallContext<'_>,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    factor: i64,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        const MIN_ZOOM: u32 = 2;
        let invalid = || {
            DesktopError::new(
                "invalid_zoom",
                "Use an integer enlargement of at least 2 with output up to 1920 pixels per edge.",
            )
        };
        let factor = u32::try_from(factor)
            .ok()
            .filter(|&z| z >= MIN_ZOOM)
            .ok_or_else(invalid)?;
        let mut capture = capture_region(region(x, y, width, height)?)?;
        if capture.width.max(capture.height) > MAX_EDGE / factor {
            return Err(invalid());
        }
        let src = image::RgbImage::from_raw(capture.width, capture.height, capture.rgb)
            .unwrap_or_else(|| panic!("Invalid capture dimensions"));
        capture.width *= factor;
        capture.height *= factor;
        capture.rgb = image::imageops::resize(
            &src,
            capture.width,
            capture.height,
            image::imageops::FilterType::Nearest,
        )
        .into_raw();
        scan(run, capture)
    })
}

fn local(b: Bounds, x: i64, y: i64) -> DesktopResult<(i64, i64)> {
    if !(i64::from(b.left)..i64::from(b.right)).contains(&x)
        || !(i64::from(b.top)..i64::from(b.bottom)).contains(&y)
    {
        return Err(DesktopError::new(
            "point_outside_control",
            "Point outside current control bounds.",
        ));
    }
    Ok((x - i64::from(b.left), y - i64::from(b.top)))
}

fn control_at(
    ctx: NativeCallContext<'_>,
    id: ImmutableString,
    x: i64,
    y: i64,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let b = bounds(run, &id)?;
        let d = run.desktop();
        let (x, y) = last_capture(&d)?.screen_at(&d.windows, x, y)?;
        local(b, x, y).map(point)
    })
}

fn control_pixel(
    ctx: NativeCallContext<'_>,
    id: ImmutableString,
    x: i64,
    y: i64,
) -> ScriptResult<Map> {
    with_run(ctx, |run| {
        let b = bounds(run, &id)?;
        let x = x.saturating_add(i64::from(b.left));
        let y = y.saturating_add(i64::from(b.top));
        local(b, x, y)?;
        image_point(run, x, y)
    })
}

fn image_point(run: &Execution, x: i64, y: i64) -> DesktopResult<Map> {
    let d = run.desktop();
    last_capture(&d)?.image_at(&d.windows, x, y).map(point)
}

fn image_at(ctx: NativeCallContext<'_>, x: i64, y: i64) -> ScriptResult<Map> {
    with_run(ctx, |run| image_point(run, x, y))
}

fn pixel(ctx: NativeCallContext<'_>, x: i64, y: i64) -> ScriptResult<Map> {
    with_run(ctx, |_| {
        let capture = capture_region(region(x, y, 1, 1)?)?;
        let [r, g, b] = capture.rgb[..] else {
            panic!("Expected one RGB pixel")
        };
        Ok(Map::from_iter([
            ("r".into(), Dynamic::from(i64::from(r))),
            ("g".into(), Dynamic::from(i64::from(g))),
            ("b".into(), Dynamic::from(i64::from(b))),
        ]))
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Condition {
    Changed,
    Stable,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VisualWait {
    condition: Condition,
    timeout_ms: u64,
    stable_ms: Option<u64>,
    interval_ms: Option<u64>,
}

fn wait_visual(
    ctx: NativeCallContext<'_>,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    options: Map,
) -> ScriptResult<bool> {
    const SAMPLE_MS: u64 = 100;
    const STABLE_MS: u64 = 300;
    with_run(ctx, |run| {
        let opt: VisualWait =
            parse(options).map_err(|e| DesktopError::new("invalid_visual_wait", e.message))?;
        let interval = Duration::from_millis(opt.interval_ms.unwrap_or(SAMPLE_MS));
        let stable = Duration::from_millis(opt.stable_ms.unwrap_or(STABLE_MS));
        let timeout = Duration::from_millis(opt.timeout_ms);
        if interval.is_zero() || timeout.is_zero() || stable.is_zero() {
            return Err(DesktopError::new(
                "invalid_visual_wait",
                "Use positive durations.",
            ));
        }
        let area = region(x, y, width, height)?;
        let start = Instant::now();
        let mut last = capture_region(area)?;
        let mut since = Instant::now();
        loop {
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Ok(false);
            }
            run.pause(interval.min(remaining))?;
            if start.elapsed() >= timeout {
                return Ok(false);
            }
            let current = capture_region(area)?;
            if start.elapsed() >= timeout {
                return Ok(false);
            }
            if current.area != last.area || current.monitors != last.monitors {
                return Err(DesktopError::new(
                    "stale_screenshot",
                    "Display layout changed while waiting.",
                ));
            }
            if current.rgb != last.rgb {
                if matches!(opt.condition, Condition::Changed) {
                    return Ok(true);
                }
                last = current;
                since = Instant::now();
            } else if matches!(opt.condition, Condition::Stable) && since.elapsed() >= stable {
                return Ok(true);
            }
        }
    })
}
