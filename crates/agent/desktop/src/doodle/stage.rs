use super::{
    DoodleCue, Mark, Source, invalid,
    native::{self, Layer, Shortcut},
    paint::Art,
    unavailable,
};
use crate::{Bounds, DesktopResult, WindowIdentity, capture::intersect, display_bounds};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[cfg(feature = "brp")]
mod brp;
#[cfg(feature = "brp")]
pub use brp::{LayerState, Snapshot};

const MAX_MARKS: usize = 24;
const MAX_PIXELS: i64 = 32 * 1024 * 1024;
const MAX_SIDE: i32 = 16384;
const DEFAULT_MS: u32 = 8000;
const MIN_MS: u32 = 1000;
const MAX_MS: u32 = 60000;
const WAIT_FOR_SPEECH: Duration = Duration::from_secs(90);
const DRAW: Duration = Duration::from_millis(480);
const REACTION: Duration = Duration::from_millis(3000);
const FADE: Duration = Duration::from_millis(520);
const LAYOUT_POLL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Stage {
    items: Vec<Item>,
    shortcut: Option<Shortcut>,
    monitors: Vec<Bounds>,
    last_layout: Option<Instant>,
}

struct Item {
    source: Source,
    anchor: Option<(WindowIdentity, Bounds)>,
    art: Art,
    layer: Layer,
    area: Bounds,
    offset: [i32; 2],
    hold: Duration,
    phase: Phase,
    drawn: bool,
}

enum Phase {
    Waiting { part: usize, deadline: Instant },
    Narrating { start: Instant },
    Showing { start: Instant, end: Instant },
}

impl Stage {
    pub fn empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn attention(&self) -> Option<(Uuid, DoodleCue)> {
        self.items
            .iter()
            .filter_map(|item| {
                let reaction = match item.phase {
                    Phase::Waiting { .. } => return None,
                    Phase::Showing { end, .. } => end - item.hold,
                    Phase::Narrating { start } => start,
                };
                Some((reaction, item))
            })
            .max_by_key(|(start, _)| *start)
            .filter(|(start, _)| start.elapsed() < REACTION)
            .map(|(_, item)| {
                (
                    item.source.session,
                    if !item.drawn {
                        DoodleCue::Drawing
                    } else {
                        DoodleCue::Expectant
                    },
                )
            })
    }

    pub fn show(&mut self, source: Source, mark: Mark) -> DesktopResult<()> {
        let ms = mark.ms.unwrap_or(DEFAULT_MS);
        if !(MIN_MS..=MAX_MS).contains(&ms) {
            return Err(invalid(format!("Use {MIN_MS} to {MAX_MS} ms.")));
        }
        let extent = mark.shape.extent()?;
        let anchor = mark
            .window
            .map(|window| window.bounds().map(|bounds| (window, bounds)))
            .transpose()?;
        if let Some((_, bounds)) = anchor
            && (extent.left < 0
                || extent.top < 0
                || extent.right > bounds.right - bounds.left
                || extent.bottom > bounds.bottom - bounds.top)
        {
            return Err(invalid("Keep window-local points inside the window."));
        }
        self.layout()?;
        let target = translate(extent, anchor.map(|(_, bounds)| bounds));
        let monitor = visible(target, &self.monitors)?;
        let scale = native::scale([
            (monitor.left + monitor.right) / 2,
            (monitor.top + monitor.bottom) / 2,
        ])?;
        let art = Art::prepare(mark.shape, mark.color, extent, scale)?;
        let (area, offset) = placement(&art, anchor.map(|(_, bounds)| bounds), &self.monitors)?;
        let width = area.right - area.left;
        let height = area.bottom - area.top;
        let used: i64 = self.items.iter().map(|item| pixels(item.area)).sum();
        if self.items.len() >= MAX_MARKS
            || width > MAX_SIDE
            || height > MAX_SIDE
            || pixels(area) + used > MAX_PIXELS
        {
            return Err(unavailable(
                "Too many or too large doodles. Clear them or use smaller shapes.",
            ));
        }
        if art.spotlight() && self.items.iter().any(|item| item.art.spotlight()) {
            return Err(invalid("Clear the previous spotlight first."));
        }
        let layer = Layer::new(width, height)?;
        if self.shortcut.is_none() {
            self.shortcut = Some(Shortcut::register()?);
        }
        let start = Instant::now();
        let hold = Duration::from_millis(u64::from(ms));
        let phase = match mark.part {
            Some(part) => Phase::Waiting {
                part,
                deadline: start + WAIT_FOR_SPEECH,
            },
            None => Phase::Showing {
                start,
                end: start + hold,
            },
        };
        let mut item = Item {
            source,
            anchor,
            art,
            layer,
            area,
            offset,
            hold,
            phase,
            drawn: false,
        };
        if !item.tick(start, &self.monitors)? {
            return Err(unavailable(
                "The target window changed while preparing the doodle.",
            ));
        }
        self.items.push(item);
        tracing::info!(session=%source.session,turn=%source.turn,part=?mark.part, ms, "已接收桌面涂鸦");
        Ok(())
    }

    pub fn clear(&mut self, session: Option<Uuid>) -> usize {
        let before = self.items.len();
        self.items
            .retain(|item| session.is_some_and(|owner| item.source.session != owner));
        let removed = before - self.items.len();
        if removed > 0 {
            tracing::info!(?session, removed, "已清除桌面涂鸦");
        }
        removed
    }

    pub fn speaking(&mut self, source: Source, part: usize) {
        let start = Instant::now();
        for item in &mut self.items {
            if item.source == source
                && matches!(item.phase, Phase::Waiting{part:p,deadline} if p<=part && deadline>start)
            {
                item.phase = Phase::Narrating { start };
                tracing::info!(session=%source.session,turn=%source.turn,part,"语音已播到桌面涂鸦标记");
            }
        }
    }

    pub fn finished(&mut self, source: Source, interrupted: bool) {
        self.items.retain_mut(|item| {
            if item.source != source {
                return true;
            }
            match item.phase {
                Phase::Showing { .. } => true,
                Phase::Waiting { .. } => false,
                Phase::Narrating { start } => {
                    item.phase = Phase::Showing {
                        start,
                        end: Instant::now() + item.hold,
                    };
                    !interrupted
                }
            }
        });
    }

    fn layout(&mut self) -> DesktopResult<()> {
        let monitors = display_bounds()?;
        if self.monitors != monitors {
            self.items.clear();
            self.monitors = monitors;
        }
        self.last_layout = Some(Instant::now());
        Ok(())
    }

    pub fn refresh(&mut self) {
        if native::clear_requested() {
            self.clear(None);
        }
        if !self.empty()
            && self
                .last_layout
                .is_none_or(|last| last.elapsed() >= LAYOUT_POLL)
            && let Err(error) = self.layout()
        {
            tracing::warn!(error=%error.message,"无法读取显示器布局，清除涂鸦");
            self.clear(None);
        }
        let now = Instant::now();
        self.items.retain_mut(|item| match item.tick(now,&self.monitors) {
            Ok(keep) => keep,
            Err(error) => {
                tracing::debug!(session=%item.source.session,code=error.code,error=%error.message,"桌面标记已失效");
                false
            }
        });
        if self.empty() {
            self.shortcut = None;
        }
    }
}

impl Item {
    fn tick(&mut self, now: Instant, monitors: &[Bounds]) -> DesktopResult<bool> {
        let (start, remaining) = match self.phase {
            Phase::Waiting { deadline, .. } => return Ok(now < deadline),
            Phase::Narrating { start } => (start, FADE),
            Phase::Showing { start, end } if now < end => (start, end - now),
            Phase::Showing { .. } => return Ok(false),
        };
        let age = now - start;
        let mut moved = false;
        if let Some((window, previous)) = self.anchor {
            let current = window.bounds()?;
            if current.right - current.left != previous.right - previous.left
                || current.bottom - current.top != previous.bottom - previous.top
            {
                return Ok(false);
            }
            if current != previous {
                let (area, offset) = placement(&self.art, Some(current), monitors)?;
                if self.art.spotlight() && area != self.area {
                    return Ok(false);
                }
                self.area = area;
                self.offset = offset;
                self.anchor = Some((window, current));
                moved = true;
            }
        }
        let draw = (age.as_secs_f32() / DRAW.as_secs_f32()).clamp(0.01, 1.);
        let opacity = (remaining.as_secs_f32() / FADE.as_secs_f32()).min(1.);
        let alpha =
            (255. * (draw * 3.).min(1.) * opacity * opacity * (3. - 2. * opacity)).max(1.) as u8;
        let redraw = self.layer.alpha == 0
            || self.art.animated(!self.drawn)
            || (moved && self.art.spotlight());
        if redraw {
            self.art.render(
                self.layer.canvas(),
                self.offset,
                1. - (1. - draw).powi(2),
                age.as_secs_f32(),
            );
        }
        self.drawn = age >= DRAW;
        if redraw || moved || self.layer.alpha != alpha {
            self.layer.present([self.area.left, self.area.top], alpha)?;
        }
        Ok(true)
    }
}

fn translate(mut bounds: Bounds, anchor: Option<Bounds>) -> Bounds {
    if let Some(window) = anchor {
        bounds.left += window.left;
        bounds.right += window.left;
        bounds.top += window.top;
        bounds.bottom += window.top;
    }
    bounds
}

fn visible(area: Bounds, monitors: &[Bounds]) -> DesktopResult<Bounds> {
    monitors
        .iter()
        .copied()
        .filter_map(|monitor| intersect(area, monitor).map(|part| (monitor, pixels(part))))
        .max_by_key(|(_, pixels)| *pixels)
        .map(|(monitor, _)| monitor)
        .ok_or_else(|| invalid("The doodle is outside all displays."))
}

fn placement(
    art: &Art,
    anchor: Option<Bounds>,
    monitors: &[Bounds],
) -> DesktopResult<(Bounds, [i32; 2])> {
    let target = translate(art.bounds, anchor);
    let monitor = visible(target, monitors)?;
    Ok(if art.spotlight() {
        (
            monitor,
            [target.left - monitor.left, target.top - monitor.top],
        )
    } else {
        (target, [0, 0])
    })
}

fn pixels(area: Bounds) -> i64 {
    i64::from(area.right - area.left) * i64::from(area.bottom - area.top)
}
