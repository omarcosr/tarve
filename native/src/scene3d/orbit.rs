//! A camera's `orbit`: dragging turns it about its target, the wheel moves it nearer or farther
//! and a right-button drag moves the target with it. A release keeps it turning, slowing down.
use bevy::math::{Quat, Vec3};

/// Radians a drag across the whole height of the scene turns the camera.
const TURN_PER_HEIGHT: f32 = std::f32::consts::TAU;
/// How fast a released turn slows down (per second, exponential).
const INERTIA_DECAY: f32 = 5.0;
/// Below this a released turn stops (radians per second).
const INERTIA_STOP: f32 = 0.02;
/// The pitch keeps short of straight up and down, where the view would flip.
const PITCH_LIMIT: f32 = std::f32::consts::FRAC_PI_2 - 0.01;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Orbit {
    pub target: Vec3,
    /// About the target's vertical axis; 0 looks along -Z from +Z.
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub auto_rotate: f32,
    /// A released drag's turn (yaw, pitch) in radians per second.
    velocity: (f32, f32),
    /// The last drag step and when it happened (seconds), for the release's velocity.
    last_step: Option<(f32, f32, f64)>,
}

impl Orbit {
    pub(crate) fn new(
        position: Vec3,
        target: Vec3,
        min_distance: f32,
        max_distance: f32,
        auto_rotate: f32,
    ) -> Self {
        let offset = position - target;
        let distance = offset.length();
        let (yaw, pitch) = if distance > f32::EPSILON {
            (
                offset.x.atan2(offset.z),
                (offset.y / distance).clamp(-1.0, 1.0).asin(),
            )
        } else {
            (0.0, 0.0)
        };
        let max_distance = max_distance.max(min_distance);
        Self {
            target,
            yaw,
            pitch: pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT),
            distance: distance.max(f32::EPSILON).clamp(min_distance, max_distance),
            min_distance,
            max_distance,
            auto_rotate,
            velocity: (0.0, 0.0),
            last_step: None,
        }
    }

    pub(crate) fn eye(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        self.target + self.distance * Vec3::new(cos_pitch * sin_yaw, sin_pitch, cos_pitch * cos_yaw)
    }

    /// The camera's place and turn: at `eye`, looking at the target, Y up.
    pub(crate) fn pose(&self) -> (Vec3, Quat) {
        let eye = self.eye();
        let forward = (self.target - eye).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(forward);
        (
            eye,
            Quat::from_mat3(&bevy::math::Mat3::from_cols(right, up, -forward)),
        )
    }

    /// A drag of `dx`, `dy` pixels in a scene `height` pixels tall, at `now` seconds.
    pub(crate) fn turn(&mut self, dx: f32, dy: f32, height: f32, now: f64) {
        let per_pixel = TURN_PER_HEIGHT / height.max(1.0);
        let (yaw, pitch) = (-dx * per_pixel, dy * per_pixel);
        self.yaw += yaw;
        self.pitch = (self.pitch + pitch).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.velocity = (0.0, 0.0);
        if let Some((_, _, at)) = self.last_step {
            let elapsed = (now - at) as f32;
            if elapsed > 0.0 {
                self.last_step = Some((yaw / elapsed, pitch / elapsed, now));
                return;
            }
        }
        self.last_step = Some((0.0, 0.0, now));
    }

    /// The drag ended at `now`: a quick one keeps turning.
    pub(crate) fn release(&mut self, now: f64) {
        if let Some((yaw, pitch, at)) = self.last_step.take()
            // A drag held still before its release does not fling.
            && now - at < 0.1
        {
            self.velocity = (yaw, pitch);
        }
    }

    /// A drag starts: whatever turn a release left stops.
    pub(crate) fn grab(&mut self) {
        self.velocity = (0.0, 0.0);
        self.last_step = None;
    }

    /// Wheel `delta` (logical px, positive towards the user): nearer or farther, by ratio.
    pub(crate) fn zoom(&mut self, delta: f32) {
        self.distance = (self.distance * (delta * 0.002).exp())
            .clamp(self.min_distance.max(1e-3), self.max_distance);
    }

    /// A right-button drag of `dx`, `dy` pixels: the target moves with the pointer, at the
    /// target's depth (`fov` vertical radians; orthographic views pass `None` and the view's height).
    pub(crate) fn pan(
        &mut self,
        dx: f32,
        dy: f32,
        height: f32,
        fov: Option<f32>,
        view_height: f32,
    ) {
        let (_, rotation) = self.pose();
        let world_height = match fov {
            Some(fov) => 2.0 * self.distance * (fov / 2.0).tan(),
            None => view_height,
        };
        let per_pixel = world_height / height.max(1.0);
        self.target += rotation * Vec3::new(-dx * per_pixel, dy * per_pixel, 0.0);
    }

    /// Whether it turns by itself now (auto-rotation or a released drag).
    pub(crate) fn moving(&self) -> bool {
        self.auto_rotate != 0.0 || self.velocity != (0.0, 0.0)
    }

    /// Turns by itself for `dt` seconds.
    pub(crate) fn advance(&mut self, dt: f32) {
        self.yaw += self.auto_rotate * dt;
        if self.velocity != (0.0, 0.0) {
            self.yaw += self.velocity.0 * dt;
            self.pitch = (self.pitch + self.velocity.1 * dt).clamp(-PITCH_LIMIT, PITCH_LIMIT);
            let decay = (-INERTIA_DECAY * dt).exp();
            self.velocity = (self.velocity.0 * decay, self.velocity.1 * decay);
            if self.velocity.0.hypot(self.velocity.1) < INERTIA_STOP {
                self.velocity = (0.0, 0.0);
            }
        }
    }
}
