use super::{Action, Cues, Motion, REACTION_SECONDS};
use agentelier_ui_chat_session::TranscriptBackdrop;
use agentelier_ui_workspace_art::PortraitPose;
use bevy::{
    camera::NormalizedRenderTarget,
    picking::pointer::{
        PointerAction, PointerButton, PointerId, PointerInput, PointerInteraction, PointerLocation,
        PointerPressState,
    },
    prelude::*,
    window::PrimaryWindow,
};

const HOVER_SECONDS: f32 = 0.48;
const DOUBLE_SECONDS: f32 = 0.4;
const FOLLOW_SECONDS: f32 = 2.4;
const HOLD_SECONDS: f32 = 0.32;
const DRAG_DISTANCE: f32 = 10.;
const TIP_RADIUS: f32 = 57.;
const FACE: Vec2 = Vec2::new(1391., 433.);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Spot {
    Head,
    Tuft,
    Hair,
    Hairpin,
    Face,
    Bow,
    Pencil,
    Star,
    Lamp,
}

impl Spot {
    fn at(p: Vec2, pose: &PortraitPose) -> Option<Self> {
        let near = |center: Vec2, radii: Vec2| ((p - center) / radii).length_squared() < 1.;
        let tip = pose.pencil_tip();
        let shaft_axis = Vec2::new(97., 207.);
        let along = ((tip - p).dot(shaft_axis) / shaft_axis.length_squared()).clamp(0., 1.);
        let shaft = tip - shaft_axis * along;
        if near(Vec2::new(1528., 268.), Vec2::new(76., 78.)) {
            Some(Self::Hairpin)
        } else if near(pose.light.zw(), Vec2::new(87., 90.)) {
            Some(Self::Star)
        } else if near(Vec2::new(1253., 73.), Vec2::new(112., 62.)) {
            Some(Self::Tuft)
        } else if near(FACE, Vec2::new(178., 125.)) {
            Some(Self::Face)
        } else if near(Vec2::new(1390., 232.), Vec2::new(255., 156.)) {
            Some(Self::Head)
        } else if near(Vec2::new(1390., 363.), Vec2::new(335., 201.)) {
            Some(Self::Hair)
        } else if near(tip, Vec2::splat(TIP_RADIUS)) || p.distance(shaft) < 35. {
            Some(Self::Pencil)
        } else if near(Vec2::new(1450., 766.), Vec2::new(106., 91.)) {
            Some(Self::Bow)
        } else if near(Vec2::new(1760., 148.), Vec2::new(112., 111.)) {
            Some(Self::Lamp)
        } else {
            None
        }
    }

    fn hover(self) -> Option<Action> {
        match self {
            Self::Face | Self::Head | Self::Hair => Some(Action::Look),
            Self::Hairpin | Self::Tuft => Some(Action::Wink),
            Self::Star | Self::Pencil => Some(Action::Spark),
            _ => None,
        }
    }

    fn drag(self) -> Option<Action> {
        match self {
            Self::Head => Some(Action::Pat),
            Self::Face => Some(Action::Nuzzle),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Contact {
    spot: Spot,
    origin: Vec2,
    offset: Vec2,
    age: f32,
    dragged: bool,
}

impl Contact {
    fn update(&mut self, p: Vec2) {
        self.offset = p - self.origin;
        self.dragged |= self.offset.length() >= DRAG_DISTANCE;
    }

    fn held(self) -> bool {
        self.dragged || self.age >= HOLD_SECONDS
    }
}

#[derive(Default)]
pub(super) struct Touch {
    pointer: Option<PointerId>,
    cursor: Option<Vec2>,
    follow: f32,
    hover: Option<(Spot, f32)>,
    contact: Option<Contact>,
    last_tap: Option<(Spot, Vec2, f32)>,
    pub(super) warmth: f32,
    pub(super) teasing: f32,
}

impl Touch {
    pub(super) fn focus(&self) -> Option<Vec2> {
        let p = self.cursor?;
        let range = Vec2::new(540., -450.);
        let eye_travel = Vec2::new(0.36, 0.24);
        (self.follow > 0.).then(|| ((p - FACE) / range).clamp_length_max(1.) * eye_travel)
    }

    #[cfg(feature = "brp")]
    pub(super) fn spot(&self) -> Option<Spot> {
        self.contact
            .map(|c| c.spot)
            .or_else(|| self.hover.map(|(s, _)| s))
    }

    pub(super) fn cheek_pull(&self) -> Option<(Vec2, Vec2)> {
        const MAX_OFFSET: f32 = 11.;
        let contact = self.contact.filter(|c| c.spot == Spot::Face && c.held())?;
        Some((
            contact.origin,
            (contact.offset * 0.46).clamp_length_max(MAX_OFFSET),
        ))
    }

    fn clear(&mut self) {
        self.pointer = None;
        self.cursor = None;
        self.follow = 0.;
        self.contact = None;
        self.last_tap = None;
        self.hover = None;
    }

    fn tap(&mut self, spot: Spot, p: Vec2) -> Action {
        const DOUBLE_RADIUS: f32 = 51.;
        let double = self
            .last_tap
            .take()
            .is_some_and(|(prev, pos, _)| spot == prev && p.distance(pos) <= DOUBLE_RADIUS);
        if !double {
            self.last_tap = Some((spot, p, DOUBLE_SECONDS));
        }
        match spot {
            Spot::Face | Spot::Tuft => {
                self.teasing = (self.teasing + 1.).min(5.);
                if self.teasing >= 3.3 {
                    Action::Pout
                } else if double {
                    Action::Laugh
                } else {
                    Action::Poke
                }
            }
            Spot::Head | Spot::Hair => {
                self.pet();
                if double || self.warmth > 2.5 {
                    Action::Nuzzle
                } else {
                    Action::Pat
                }
            }
            Spot::Hairpin => {
                if double {
                    Action::Laugh
                } else {
                    Action::Wink
                }
            }
            Spot::Star => Action::Spark,
            Spot::Pencil => {
                if double {
                    Action::Work
                } else {
                    Action::Scribble
                }
            }
            Spot::Bow => Action::Finish,
            Spot::Lamp => Action::Glow,
        }
    }

    fn pet(&mut self) {
        self.warmth = (self.warmth + 1.).min(5.);
        self.teasing = (self.teasing - 1.5).max(0.);
    }

    fn tick(&mut self, dt: f32) {
        self.warmth = (self.warmth - dt / 30.).max(0.);
        self.teasing = (self.teasing - dt / 3.).max(0.);
        self.follow = (self.follow - dt).max(0.);
        self.last_tap = self
            .last_tap
            .and_then(|(spot, p, t)| (t > dt).then_some((spot, p, t - dt)));
    }

    fn point(&mut self, p: Vec2, pose: &PortraitPose, dt: f32) -> Option<Action> {
        let moved = self.cursor != Some(p);
        if moved {
            self.cursor = Some(p);
            self.follow = FOLLOW_SECONDS;
        }
        if let Some(c) = &mut self.contact {
            c.update(p);
            c.age += dt;
            return if c.held() { c.spot.drag() } else { None };
        }
        // A lifting wrist can take the pencil out from under a stationary pointer.
        if !moved && matches!(self.hover, Some((Spot::Pencil, t)) if t >= HOVER_SECONDS) {
            return None;
        }
        let Some(spot) = Spot::at(p, pose) else {
            self.hover = None;
            return None;
        };
        let elapsed = self
            .hover
            .filter(|(s, _)| *s == spot)
            .map_or(0., |(_, t)| t);
        self.hover = Some((spot, elapsed + dt));
        if elapsed < HOVER_SECONDS && elapsed + dt >= HOVER_SECONDS {
            return spot.hover();
        }
        None
    }
}

pub(super) fn interact(
    primary: Single<(Entity, &Window), With<PrimaryWindow>>,
    pointers: Query<(
        &PointerId,
        &PointerLocation,
        &PointerInteraction,
        &PointerPressState,
    )>,
    background: Query<(), With<TranscriptBackdrop>>,
    mut events: MessageReader<PointerInput>,
    mut motion: ResMut<Motion>,
    pose: Res<PortraitPose>,
    mut cues: ResMut<Cues>,
    time: Res<Time>,
) {
    let dt = time.delta_secs();
    let (entity, window) = *primary;
    cues.touch.tick(dt);
    let pointer = pointers
        .iter()
        .filter_map(|(id, location, hits, pressed)| {
            let loc = location.location()?;
            let NormalizedRenderTarget::Window(target) = loc.target else {
                return None;
            };
            if target.entity() != entity {
                return None;
            }
            match id {
                PointerId::Mouse if window.focused => {}
                PointerId::Custom(_) => {}
                _ => return None,
            }
            Some((
                *id,
                loc.position,
                pressed.is_primary_pressed(),
                hits.get_nearest_hit()
                    .is_some_and(|(hit, _)| background.contains(*hit)),
            ))
        })
        .max_by_key(|(id, ..)| matches!(id, PointerId::Custom(_)));

    let Some((id, cursor, pressed, true)) = pointer.filter(|_| {
        window.visible && cues.task.is_none() && cues.voice.is_none() && cues.typing_left <= 0.
    }) else {
        events.clear();
        cues.touch.clear();
        return;
    };
    let canvas = Vec2::new(1920., 1080.);
    let focus = Vec2::new(0.66, 0.385);
    let scale = (window.size() / canvas).max_element();
    let point = |p| focus * canvas + (p - focus * window.size()) / scale;
    let touch = &mut cues.touch;
    if touch.pointer != Some(id) {
        touch.clear();
        touch.pointer = Some(id);
    }
    let mut response = None;
    for event in events.read().filter(|e| e.pointer_id == id) {
        let p = point(event.location.position);
        match event.action {
            PointerAction::Press(PointerButton::Primary) => {
                touch.contact = Spot::at(p, &pose).map(|spot| Contact {
                    spot,
                    origin: p,
                    offset: Vec2::ZERO,
                    age: 0.,
                    dragged: false,
                });
            }
            PointerAction::Move { .. } => {
                if let Some(c) = &mut touch.contact {
                    c.update(p);
                }
            }
            PointerAction::Release(PointerButton::Primary) => {
                if let Some(mut c) = touch.contact.take() {
                    c.update(p);
                    touch.hover = Spot::at(p, &pose).map(|spot| (spot, HOVER_SECONDS));
                    if c.held() {
                        touch.last_tap = None;
                        response = c.spot.drag();
                        if matches!(c.spot, Spot::Head | Spot::Face) {
                            touch.pet();
                            if touch.warmth >= 2.5 {
                                response = Some(Action::Laugh);
                            }
                        }
                    } else {
                        response = Some(touch.tap(c.spot, p));
                    }
                }
            }
            PointerAction::Cancel => touch.clear(),
            _ => {}
        }
    }
    // A selection or scrollbar drag may cross empty space without starting there.
    if pressed && touch.contact.is_none() {
        touch.clear();
        return;
    }
    let hover = touch.point(point(cursor), &pose, dt);
    if let Some(action) = response.or(hover) {
        if response.is_some()
            && motion.action == action
            && !matches!(action, Action::Pat | Action::Nuzzle)
        {
            motion.age = 0.;
        }
        let duration = match action {
            Action::Glow => super::motion::GLOW_SECONDS,
            _ => REACTION_SECONDS,
        };
        cues.reaction = Some((action, duration));
    }
}
