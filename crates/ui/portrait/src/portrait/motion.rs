mod expression;

use super::touch::Touch;
use agentelier_bridge_connection::{VoiceEmotion, VoiceSample};
use agentelier_ui_workspace_art::PortraitPose;
use bevy::prelude::*;
use expression::{Expression, pulse, ramp};
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Action {
    #[default]
    Greeting,
    Rest,
    Write,
    Daydream,
    Drowsy,
    Nap,
    Listen,
    Think,
    Work,
    Explain,
    Talk,
    Nod,
    Finish,
    Puzzled,
    Wink,
    Spark,
    Look,
    Pat,
    Nuzzle,
    Poke,
    Pout,
    Soothe,
    Laugh,
    Scribble,
    Glow,
}

pub(super) const GLOW_SECONDS: f32 = 4.;
pub(super) const MAX_STEP: f32 = 0.075;

pub(super) fn idle(seconds: f32) -> Action {
    const WRITE: f32 = 7.;
    const GLANCE: f32 = 16.;
    const RETURN: f32 = 21.;
    const SECOND_NOTE: f32 = 34.;
    const YAWN: f32 = 56.;
    const NAP: f32 = 67.;
    const CYCLE: f32 = 90.;
    match seconds % CYCLE {
        t if t < WRITE => Action::Rest,
        t if t < GLANCE => Action::Write,
        t if t < RETURN => Action::Daydream,
        t if t < SECOND_NOTE => Action::Rest,
        t if t < YAWN => Action::Write,
        t if t < NAP => Action::Drowsy,
        _ => Action::Nap,
    }
}

#[derive(Resource, Default)]
pub(super) struct Motion {
    pub(super) action: Action,
    pub(super) age: f32,
    pub(super) elapsed: f64,
    blink_at: f64,
    blink_index: usize,
    lids: Vec2,
    arm: Arm,
    talking: bool,
    beat: f32,
    pull_velocity: Vec2,
}

#[derive(Default)]
struct Arm {
    lift: f32,
    velocity: f32,
    stroke: f32,
}

impl Arm {
    fn advance(&mut self, dt: f32, target: f32) -> f32 {
        const CONTACT: f32 = -0.80;
        const CONTACT_TOLERANCE: f32 = 0.014;
        const WRIST_RATE: f32 = 8.5;
        const STROKE_RATE: f32 = 27.;

        // Exact critically damped motion retains velocity when attention changes mid-reach.
        let height = target.max(CONTACT);
        let offset = self.lift - height;
        let impulse = self.velocity + WRIST_RATE * offset;
        let decay = (-WRIST_RATE * dt).exp();
        self.lift = height + (offset + impulse * dt) * decay;
        self.velocity = (self.velocity - WRIST_RATE * impulse * dt) * decay;

        // The final fraction of the parameter moves the point across the paper.
        let stroke = if self.lift <= CONTACT + CONTACT_TOLERANCE {
            target - height
        } else {
            0.
        };
        self.stroke += (stroke - self.stroke) * (1. - (-STROKE_RATE * dt).exp());
        self.lift + self.stroke
    }
}

impl Motion {
    pub(super) fn advance(
        &mut self,
        dt: f32,
        mut action: Action,
        voice: Option<VoiceSample>,
        feeling: Option<VoiceEmotion>,
        touch: &Touch,
        pose: &mut PortraitPose,
    ) {
        const INTRO: f64 = 2.1;
        if self.elapsed < INTRO && action == Action::Rest && self.action == Action::Greeting {
            action = Action::Greeting;
        }
        if self.action != action {
            self.action = action;
            self.age = 0.;
        }
        if self.elapsed == 0. {
            self.lids = Vec2::ONE;
            self.blink_at = 1.52;
        }
        self.age += dt;
        self.elapsed += f64::from(dt);
        let clock = (self.elapsed % 3600.) as f32;
        let wave = |period: f32| (TAU * clock / period).sin();
        let mut target = Expression::compose(action, self.age, clock);
        if let Some(sample) = voice {
            target.feel(sample.emotion, sample.intensity);
            let accent = if sample.emphasis { 1. } else { 0.55 };
            self.beat = (self.beat * (-dt * 7.).exp()).max(sample.accent * accent);
            let beat = self.beat;
            target.mouth = sample.mouth * (1. - 0.43 * sample.brightness);
            target.smile += (sample.brightness - 0.35) * sample.mouth * 0.85;
            target.head.y -= 0.72 * beat;
            target.brow += 0.66 * beat;
            target.hand += 0.71 * beat;
            target.tuft += 0.44 * beat;
            target.light += 0.21 * beat;
            if sample.emphasis {
                target.gaze = Vec2::ZERO;
                target.hand += 0.17 * sample.mouth;
            }
        } else if let Some(emotion) = feeling {
            target.feel(emotion, 0.87);
        } else if matches!(action, Action::Rest | Action::Look | Action::Daydream) {
            if let Some(focus) = touch.focus() {
                target.gaze = focus;
                target.head = focus * 0.28;
            }
            target.smile += 0.068 * touch.warmth;
            target.blush += 0.087 * touch.warmth;
        }
        if voice.is_none() {
            self.beat = 0.;
        }
        let pull = touch.cheek_pull();
        if let Some((_, delta)) = pull {
            let direction = delta / 28.;
            target.head += direction * Vec2::new(0.38, -0.38);
            target.tilt += 0.23 * direction.x;
        }
        self.stage(dt, pull, pose);
        let blink = self.blink(action);
        let speed = |hz: f32| 1. - (-dt * hz).exp();
        let glide =
            |value: &mut f32, to: f32, hz: f32| *value = value.lerp(to.clamp(-1., 1.), speed(hz));
        let before = pose.head_x;
        glide(&mut pose.head_x, target.head.x, 6.2);
        glide(&mut pose.head_y, target.head.y, 6.4);
        let breath_period = if action == Action::Nap { 5.3 } else { 3.9 };
        glide(&mut pose.breath, 0.5 - 0.49 * wave(breath_period), 5.1);
        let inertia = (before - pose.head_x) / dt.max(0.001);
        glide(
            &mut pose.hair,
            0.36 * wave(4.63) + 0.31 * inertia + target.tilt * 0.31,
            3.7,
        );
        self.lids = self.lids.lerp(
            target.eyes,
            speed(if action == Action::Wink { 38. } else { 11. }),
        );
        pose.left_eye = self.lids.x * (1. - blink.x);
        pose.right_eye = self.lids.y * (1. - blink.y);
        glide(&mut pose.gaze_x, target.gaze.x, 24.);
        glide(&mut pose.gaze_y, target.gaze.y, 24.);
        if self.talking && voice.is_none() {
            pose.mouth = 0.;
        }
        self.talking = voice.is_some();
        glide(
            &mut pose.mouth,
            target.mouth,
            if self.talking { 38. } else { 14. },
        );
        glide(&mut pose.brow, target.brow, 12.);
        glide(&mut pose.smile, target.smile, 14.);
        // The open-mouth mesh folds over itself when combined with a deep frown.
        let frown_limit = -1. + 0.86 * ramp(pose.mouth / 0.35);
        pose.smile = pose.smile.max(frown_limit);
        glide(&mut pose.blush, target.blush, 3.6);
        glide(&mut pose.tilt, target.tilt, 5.3);
        glide(&mut pose.lean, target.lean, 4.3);
        pose.hand = self.arm.advance(dt, target.hand);
        let tuft_period = 3.17;
        glide(
            &mut pose.tuft,
            target.tuft + 0.22 * wave(tuft_period) + 0.22 * inertia,
            6.1,
        );
        glide(&mut pose.star, target.light, 10.);
        pose.light = Vec4::new(clock, pose.star, 1014., 280. - 12. * pose.star);
    }

    fn stage(&mut self, dt: f32, pull: Option<(Vec2, Vec2)>, pose: &mut PortraitPose) {
        let age = self.age;
        pose.glow = if self.action == Action::Glow {
            pulse(age, 0., 0.79, GLOW_SECONDS)
        } else {
            (pose.glow - dt * 3.).max(0.)
        };

        let mut offset = pose.pull.zw();
        let settled = 0.001;
        if pull.is_none() && offset.length() < settled && self.pull_velocity.length() < settled {
            self.pull_velocity = Vec2::ZERO;
            pose.pull = Vec4::ZERO;
            return;
        }
        let target = if let Some((center, delta)) = pull {
            pose.pull.x = center.x;
            pose.pull.y = center.y;
            delta
        } else {
            Vec2::ZERO
        };
        // Integrate the spring in small steps so a lost frame cannot amplify a release.
        let step = 1. / 120.;
        let mut left = dt;
        while left > 0. {
            let h = left.min(step);
            let stiffness = 540.;
            let damping = 24.;
            self.pull_velocity +=
                ((target - offset) * stiffness - self.pull_velocity * damping) * h;
            offset += self.pull_velocity * h;
            left -= h;
        }
        pose.pull.z = offset.x;
        pose.pull.w = offset.y;
    }

    fn blink(&mut self, action: Action) -> Vec2 {
        const INTERVALS: [f64; 9] = [3.72, 5.36, 2.4, 0.39, 4.7, 2.9, 6.2, 3.09, 4.27];
        const CLOSE: f32 = 0.072;
        const HOLD: f32 = 0.025;
        const OPEN: f32 = 0.124;
        const DURATION: f32 = CLOSE + HOLD + OPEN;
        const LAG: f32 = 0.007;
        const WINK_RECOVERY: f64 = 1.35;

        // Finish an in-flight blink before the deliberate wink. Defer only future blinks.
        if action == Action::Wink && self.elapsed < self.blink_at {
            self.blink_at = self.blink_at.max(self.elapsed + WINK_RECOVERY);
        }
        let t = (self.elapsed - self.blink_at) as f32;
        if t > DURATION + LAG {
            self.blink_at += INTERVALS[self.blink_index];
            self.blink_index = (self.blink_index + 1) % INTERVALS.len();
        }
        let eyelid = |s: f32| ramp(s / CLOSE) * ramp((DURATION - s) / OPEN);
        Vec2::new(eyelid(t), eyelid(t - LAG))
    }
}
