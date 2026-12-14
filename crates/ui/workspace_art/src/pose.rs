use bevy::prelude::*;

const STAR_LIGHT: Vec4 = Vec4::new(0.0, 1.0, 1014.0, 268.0);

#[derive(Resource, Clone, Copy, PartialEq)]
pub struct PortraitPose {
    pub head_x: f32,
    pub head_y: f32,
    pub breath: f32,
    pub hair: f32,
    pub left_eye: f32,
    pub right_eye: f32,
    pub gaze_x: f32,
    pub gaze_y: f32,
    pub mouth: f32,
    pub brow: f32,
    pub smile: f32,
    pub blush: f32,
    pub tilt: f32,
    pub lean: f32,
    pub hand: f32,
    pub tuft: f32,
    pub star: f32,
    pub light: Vec4,
    pub pull: Vec4,
    pub glow: f32,
}

impl Default for PortraitPose {
    fn default() -> Self {
        Self {
            head_x: 0.0,
            head_y: 0.0,
            breath: 0.0,
            hair: 0.0,
            left_eye: 1.0,
            right_eye: 1.0,
            gaze_x: 0.0,
            gaze_y: 0.0,
            mouth: 1.0,
            brow: 0.0,
            smile: 0.0,
            blush: 0.0,
            tilt: 0.0,
            lean: 0.0,
            hand: 0.0,
            tuft: 0.0,
            star: 1.0,
            light: STAR_LIGHT,
            pull: Vec4::ZERO,
            glow: 0.,
        }
    }
}

impl PortraitPose {
    pub fn pencil_tip(&self) -> Vec2 {
        // The writing grip rotates around the tip. Only the pivot translation
        // from the model's hand keyforms contributes to its canvas position.
        let hand = self.hand;
        let lift = ((hand + 0.8) / 1.8).clamp(0., 1.);
        let stroke = ((hand + 0.9) * 10.).clamp(-1., 1.);
        let paper = Vec2::new(1067., 919.);
        let rise = Vec2::new(16., -151.) * lift;
        let arc = Vec2::new(-10., -15.) * lift * (1. - lift);
        paper + rise + arc + Vec2::new(9., -2.) * stroke
    }
}
