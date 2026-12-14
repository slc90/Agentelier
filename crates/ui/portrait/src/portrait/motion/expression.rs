use super::Action;
use agentelier_bridge_connection::VoiceEmotion;
use bevy::prelude::*;
use std::f32::consts::TAU;

pub(super) struct Expression {
    pub(super) eyes: Vec2,
    pub(super) gaze: Vec2,
    pub(super) head: Vec2,
    pub(super) tilt: f32,
    pub(super) lean: f32,
    pub(super) mouth: f32,
    pub(super) smile: f32,
    pub(super) brow: f32,
    pub(super) blush: f32,
    pub(super) hand: f32,
    pub(super) tuft: f32,
    pub(super) light: f32,
}

pub(super) fn ramp(t: f32) -> f32 {
    let u = t.clamp(0., 1.);
    u * u * (3. - 2. * u)
}

pub(super) fn pulse(t: f32, start: f32, hold: f32, end: f32) -> f32 {
    ramp((t - start) / (hold - start)) * ramp((end - t) / (end - hold))
}

impl Expression {
    pub(super) fn compose(action: Action, age: f32, clock: f32) -> Self {
        let wave = |period: f32| (clock * TAU / period).sin();
        let nod = pulse(age, 0.1, 0.37, 0.84);
        let mut e = Self {
            eyes: Vec2::splat(0.96),
            gaze: Vec2::new(0.27 * wave(8.3), 0.14 * wave(6.8)),
            head: Vec2::new(0.18 * wave(8.3), 0.14 * wave(6.8)),
            tilt: 0.16 * wave(10.4),
            lean: 0.16 * wave(8.1),
            mouth: 0.,
            smile: 0.26,
            brow: 0.,
            blush: 0.,
            hand: 0.03 + 0.1 * wave(5.4),
            tuft: 0.,
            light: 0.68 + 0.16 * wave(3.8),
        };
        match action {
            Action::Greeting => {
                e.mouth = 1. - ramp((age - 0.9) / 1.1);
                e.light = 1.;
                e.head.y = -0.25 * nod;
                e.hand = 0.35 * nod;
            }
            Action::Rest => {}
            Action::Write | Action::Work | Action::Nap | Action::Drowsy => {
                let sleep = matches!(action, Action::Nap | Action::Drowsy);
                let speed = if action == Action::Work { 1.32 } else { 0.83 };
                let phase = age * speed;
                let pause = pulse((phase / 3.7).fract(), 0.66, 0.83, 1.);
                let stroke = (phase * 12.).sin() * 0.54 + (phase * 5.1).sin() * 0.39;
                e.hand = -0.90
                    + if sleep {
                        0.
                    } else {
                        0.093 * stroke * (1. - pause)
                    };
                e.light = 0.30 + 0.035 * wave(4.6);
                e.gaze = Vec2::new(-0.72 + 0.18 * wave(3.1), -0.94);
                e.head = Vec2::new(-0.68 + 0.12 * wave(4.1), -0.83 + 0.09 * pause);
                e.tilt = 0.52 + 0.11 * wave(5.9);
                e.lean = -0.47;
                e.smile = -0.19;
                e.eyes = Vec2::splat(0.83 + 0.03 * wave(5.4));
                e.brow = -0.18;
                e.tuft = -0.26;
                if sleep {
                    let sleepy = if action == Action::Nap {
                        1.
                    } else {
                        0.55 + 0.43 * wave(3.2)
                    };
                    e.eyes = Vec2::splat(0.74 * (1. - sleepy));
                    e.tuft = -0.82;
                    e.head.y = -0.55 - 0.45 * sleepy;
                    e.tilt = -0.74;
                    e.lean = -0.67;
                    e.mouth = 0.49 * pulse(age, 1.1, 2.1, 3.4);
                    e.smile = -0.67 * e.mouth;
                }
            }
            Action::Daydream | Action::Think | Action::Puzzled => {
                let worried = action == Action::Puzzled;
                let down = if worried { -0.52 } else { 0.62 };
                e.gaze = Vec2::new(-0.81, down);
                e.head = Vec2::new(-0.56, down * 0.64);
                e.brow = if worried { -0.9 } else { -0.31 };
                e.smile = if worried { -0.78 } else { -0.36 };
                e.tilt = -0.69;
                e.eyes = Vec2::new(0.85, 0.93);
                e.hand = 0.33 + 0.23 * wave(3.92);
                e.tuft = -0.34;
                e.light = if worried { 0.33 } else { 0.48 };
            }
            Action::Listen | Action::Look => {
                let writing = action == Action::Listen;
                e.gaze = if writing {
                    Vec2::new(-0.7, -0.89)
                } else {
                    Vec2::ZERO
                };
                e.head = e.gaze * 0.54;
                e.tilt = if writing { 0.69 } else { 0.17 };
                e.brow = 0.46;
                e.tuft = 0.63;
                e.lean = if writing { -0.31 } else { -0.09 };
                e.hand = 0.16;
                e.light = 0.87 + 0.08 * wave(3.8);
                e.blush = if writing { 0.1 } else { 0.63 };
                e.smile = 0.6;
            }
            Action::Nod => {
                e.gaze = Vec2::new(0., -0.24 * nod);
                e.head.y = -0.58 * nod;
                e.eyes = Vec2::splat(0.91 - 0.73 * nod);
                e.brow = -0.22;
                e.tilt = -0.16;
                e.smile = 0.06;
                e.hand = -0.09 * nod;
                e.light = 0.44;
            }
            Action::Wink | Action::Spark | Action::Finish => {
                let wink = action == Action::Wink;
                let arc = pulse(age, 0., 0.44, 1.69);
                e.gaze = if action == Action::Spark {
                    Vec2::new(-1., 0.65)
                } else {
                    Vec2::ZERO
                };
                e.tilt = if wink { -0.91 } else { 0.48 };
                e.head.y = 0.52 * arc - 0.42 * nod;
                e.hand = 0.12 + 0.82 * arc;
                e.tuft = arc;
                e.brow = 0.65 * arc;
                e.light = 1.;
                e.smile = 0.71;
                e.mouth = 0.94 * arc;
                e.blush = 0.77;
                if wink {
                    e.eyes.x *= 1. - ramp((age - 0.3) / 0.095) * ramp((1.12 - age) / 0.17);
                }
            }
            Action::Pat | Action::Nuzzle | Action::Laugh => {
                let laugh = action == Action::Laugh;
                let rock = wave(if laugh { 0.39 } else { 1.54 });
                e.eyes = Vec2::splat(if laugh { 0. } else { 0.09 });
                e.head = Vec2::new(0.38 * rock, if laugh { 0.57 + 0.2 * rock } else { -0.45 });
                e.tilt = if action == Action::Pat {
                    -0.35
                } else {
                    0.73 * rock
                };
                e.lean = 0.46 * rock;
                e.tuft = 0.54 + 0.39 * rock;
                e.smile = 1.;
                e.blush = 0.95;
                e.hand = if laugh { 0.55 + 0.25 * rock } else { -0.3 };
                e.mouth = if laugh { 0.75 + 0.24 * rock } else { 0. };
                e.light = 1.;
            }
            Action::Poke | Action::Pout => {
                let sulk = action == Action::Pout;
                let startle = pulse(age, 0., 0.18, 0.77);
                e.eyes = if sulk {
                    Vec2::splat(0.54)
                } else {
                    Vec2::new(1. - startle, 1.)
                };
                e.gaze = if sulk {
                    Vec2::new(0.96, -0.4)
                } else {
                    Vec2::ZERO
                };
                e.head = if sulk {
                    Vec2::new(0.89, -0.56)
                } else {
                    Vec2::new(0.72, 0.85) * startle
                };
                e.tilt = if sulk { 0.87 } else { -0.74 };
                e.brow = if sulk { -0.96 } else { 0.93 };
                e.smile = if sulk { -0.52 } else { 0.08 };
                e.blush = 0.86;
                e.tuft = if sulk { -1. } else { 1. };
                e.hand = 0.13 + 0.75 * startle;
                e.light = if sulk { 0.18 } else { 1. };
            }
            Action::Soothe => {
                e.gaze = Vec2::ZERO;
                e.head.y = -0.54 * pulse(age, 0., 0.78, 1.7);
                e.tilt = -0.62;
                e.lean = -0.49;
                e.eyes = Vec2::splat(0.72);
                e.light = 0.58;
                e.hand = -0.62;
            }
            Action::Scribble => {
                e.gaze = Vec2::new(-0.71, -1.);
                e.head = e.gaze * 0.88;
                e.hand = -0.9 + 0.1 * wave(0.39);
                e.smile = 0.64;
                e.tilt = 0.53;
                e.tuft = 0.85;
            }
            Action::Glow => {
                e.gaze = Vec2::new(1., 0.81);
                e.head = e.gaze * 0.83;
                e.tilt = -0.69;
                e.lean = 0.63;
                e.hand = -0.8;
                e.tuft = 0.96;
                e.smile = 0.83;
                e.light = 1.;
            }
            Action::Explain | Action::Talk => {
                e.gaze = Vec2::new(-0.23, 0.);
                e.head.y = 0.25 * wave(3.9) - 0.41 * nod;
                e.hand = 0.22 + 0.39 * nod + 0.12 * wave(4.);
                e.tilt = 0.38 * wave(5.1);
                e.smile = 0.5;
                e.light = 0.93;
            }
        }
        e
    }

    pub(super) fn feel(&mut self, emotion: VoiceEmotion, strength: f32) {
        use VoiceEmotion::*;
        let (smile, brow, tilt, eyes, tuft, blush) = match emotion {
            Natural => return,
            Calm => (0.1, 0.1, 0.05, 0.9, -0.35, 0.),
            Happy => (0.86, 0.46, -0.58, 0.85, 0.59, 0.72),
            Excited => (0.91, 0.82, 0.55, 1., 1., 0.89),
            Surprised => (-0.72, 1., 0.53, 1., 0.94, 0.22),
            Confused => (-0.58, -0.74, -0.93, 0.95, -0.2, 0.),
            Sad => (-0.96, -0.95, -0.52, 0.76, -0.94, 0.),
            Annoyed => (-0.83, -0.42, 0.42, 0.7, -0.47, 0.4),
            Disgusted => (-1., -0.85, -0.86, 0.54, -0.78, 0.12),
            Impatient => (-0.46, -0.27, 0.78, 0.78, 0.48, 0.32),
        };
        self.smile = self.smile.lerp(smile, strength);
        self.brow = self.brow.lerp(brow, strength);
        self.tilt = self.tilt.lerp(tilt, strength);
        self.tuft = self.tuft.lerp(tuft, strength);
        self.blush = self.blush.lerp(blush, strength);
        self.eyes = self.eyes.lerp(Vec2::splat(eyes), strength);
    }
}
