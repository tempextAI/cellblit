//! Closed-form analytic spring physics using perceptual
//! `Spring(duration, bounce)` parameterization with zero external dependencies.
//!
//! ```text
//! omega = 2 * pi / duration          stiffness k = omega^2    (mass = 1)
//! zeta  = 1 - bounce                 (bounce >= 0: underdamped / critical)
//! zeta  = 1 / (1 + bounce)           (bounce <  0: overdamped)
//! ```
//!
//! Because evaluation is analytical, sampling at any elapsed time `t` is exact
//! and deterministic across terminal and GPU hosts. Under
//! [`MotionPreference::Reduced`], [`SpringState::advance_with_preference`]
//! snaps directly to the target with zero residual velocity.

#![forbid(unsafe_code)]

use std::f64::consts::TAU;
use std::fmt;
use std::time::Duration;

use crate::post::MotionPreference;

/// Validation error returned when constructing a [`Spring`] with invalid parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpringError {
    /// Duration must be finite and strictly in `(0.0, 1e4)` seconds.
    InvalidDuration,
    /// Bounce must be finite and strictly in `(-1.0, 1.0)`.
    InvalidBounce,
    /// Stiffness, damping, and mass must all be finite and strictly positive.
    InvalidPhysics,
}

impl fmt::Display for SpringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDuration => {
                f.write_str("spring duration must be finite and in (0, 10000) seconds")
            }
            Self::InvalidBounce => f.write_str("spring bounce must be finite and in (-1, 1)"),
            Self::InvalidPhysics => {
                f.write_str("spring stiffness, damping, and mass must be finite and > 0")
            }
        }
    }
}

impl std::error::Error for SpringError {}

/// Critically damped, underdamped, or overdamped unit-mass spring parameterized
/// by perceptual duration (seconds) and bounce `(-1, 1)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    duration: f32,
    bounce: f32,
}

impl Spring {
    /// Fast critically damped settle (`duration = 0.25s`, `bounce = 0.0`).
    pub const SNAPPY: Self = Self {
        duration: 0.25,
        bounce: 0.0,
    };

    /// Balanced critically damped transition (`duration = 0.35s`, `bounce = 0.0`).
    pub const SMOOTH: Self = Self {
        duration: 0.35,
        bounce: 0.0,
    };

    /// Playful underdamped spring (`duration = 0.40s`, `bounce = 0.30`).
    pub const BOUNCY: Self = Self {
        duration: 0.40,
        bounce: 0.30,
    };

    /// Standard calm UI settle (`duration = 0.30s`, `bounce = 0.0`).
    pub const SETTLE: Self = Self {
        duration: 0.30,
        bounce: 0.0,
    };

    /// Validate and construct a spring from `duration` (seconds) and `bounce` in `(-1, 1)`.
    ///
    /// # Errors
    ///
    /// Returns [`SpringError::InvalidDuration`] if `duration` is non-finite or
    /// outside `(0.0, 10_000.0)`, or [`SpringError::InvalidBounce`] if `bounce`
    /// is non-finite or outside `(-1.0, 1.0)`.
    pub fn try_new(duration: f32, bounce: f32) -> Result<Self, SpringError> {
        if !duration.is_finite() || duration <= 0.0 || duration >= 1e4 {
            return Err(SpringError::InvalidDuration);
        }
        if !bounce.is_finite() || bounce <= -1.0 || bounce >= 1.0 {
            return Err(SpringError::InvalidBounce);
        }
        Ok(Self { duration, bounce })
    }

    /// Construct a spring from classical `(stiffness, damping, mass)` parameters.
    ///
    /// # Errors
    ///
    /// Returns [`SpringError::InvalidPhysics`] if any parameter is non-finite or `<= 0.0`,
    /// or a duration/bounce error if the derived parameters fall out of bounds.
    pub fn from_stiffness_damping(
        stiffness: f32,
        damping: f32,
        mass: f32,
    ) -> Result<Self, SpringError> {
        if !stiffness.is_finite()
            || !damping.is_finite()
            || !mass.is_finite()
            || stiffness <= 0.0
            || damping <= 0.0
            || mass <= 0.0
        {
            return Err(SpringError::InvalidPhysics);
        }
        let omega = (f64::from(stiffness) / f64::from(mass)).sqrt();
        let zeta = f64::from(damping) / (2.0 * (f64::from(stiffness) * f64::from(mass)).sqrt());
        let duration = (TAU / omega) as f32;
        let bounce = if zeta <= 1.0 {
            (1.0 - zeta) as f32
        } else {
            (1.0 / zeta - 1.0) as f32
        };
        Self::try_new(duration, bounce.clamp(-0.999, 0.999))
    }

    /// Perceptual duration in seconds.
    #[must_use]
    pub const fn duration(self) -> f32 {
        self.duration
    }

    /// Bounce parameter in `(-1, 1)` (`0` = critical, `> 0` = underdamped, `< 0` = overdamped).
    #[must_use]
    pub const fn bounce(self) -> f32 {
        self.bounce
    }

    /// Angular frequency `omega = 2*pi / duration` in rad/s.
    #[must_use]
    pub fn omega(self) -> f64 {
        TAU / f64::from(self.duration)
    }

    /// Damping ratio `zeta`.
    #[must_use]
    pub fn zeta(self) -> f64 {
        let b = f64::from(self.bounce);
        if b >= 0.0 { 1.0 - b } else { 1.0 / (1.0 + b) }
    }

    /// Closed-form `(position, velocity)` at elapsed time `t_secs` seconds when
    /// moving from `(x0, v0)` toward `target`.
    #[must_use]
    pub fn sample(self, x0: f32, v0: f32, target: f32, t_secs: f32) -> (f32, f32) {
        if !t_secs.is_finite() || t_secs <= 0.0 {
            return (x0, v0);
        }
        let t = f64::from(t_secs);
        let w = self.omega();
        let z = self.zeta();
        let y0 = f64::from(x0) - f64::from(target);
        let dy0 = f64::from(v0);

        let (y, dy) = if (z - 1.0).abs() < 1e-6 {
            // Critically damped: y(t) = (A + B*t) * exp(-w*t)
            let decay = (-w * t).exp();
            let a = y0;
            let b = dy0 + w * y0;
            let pos = (a + b * t) * decay;
            let vel = (b - w * (a + b * t)) * decay;
            (pos, vel)
        } else if z < 1.0 {
            // Underdamped: y(t) = exp(-z*w*t) * (A*cos(wd*t) + B*sin(wd*t))
            let wd = w * (1.0 - z * z).sqrt();
            let decay = (-z * w * t).exp();
            let a = y0;
            let b = (dy0 + z * w * y0) / wd;
            let (sin_wt, cos_wt) = (wd * t).sin_cos();
            let osc = a * cos_wt + b * sin_wt;
            let d_osc = -a * wd * sin_wt + b * wd * cos_wt;
            let pos = decay * osc;
            let vel = decay * (d_osc - z * w * osc);
            (pos, vel)
        } else {
            // Overdamped: y(t) = c1*exp(r1*t) + c2*exp(r2*t)
            let disc = (z * z - 1.0).sqrt();
            let r1 = -w * (z - disc);
            let r2 = -w * (z + disc);
            let denom = r1 - r2;
            let c1 = (dy0 - r2 * y0) / denom;
            let c2 = (r1 * y0 - dy0) / denom;
            let e1 = (r1 * t).exp();
            let e2 = (r2 * t).exp();
            let pos = c1 * e1 + c2 * e2;
            let vel = c1 * r1 * e1 + c2 * r2 * e2;
            (pos, vel)
        };

        ((f64::from(target) + y) as f32, dy as f32)
    }
}

impl Default for Spring {
    fn default() -> Self {
        Self::SETTLE
    }
}

/// Stateful scalar spring follower with retargeting and reduced-motion snap.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpringState {
    position: f32,
    velocity: f32,
}

impl SpringState {
    /// Start at rest at `initial_position`.
    #[must_use]
    pub const fn new(initial_position: f32) -> Self {
        Self {
            position: initial_position,
            velocity: 0.0,
        }
    }

    /// Current scalar position.
    #[must_use]
    pub const fn position(self) -> f32 {
        self.position
    }

    /// Current scalar velocity (units per second).
    #[must_use]
    pub const fn velocity(self) -> f32 {
        self.velocity
    }

    /// Immediately jump to `target` with zero velocity.
    pub const fn snap(&mut self, target: f32) {
        self.position = target;
        self.velocity = 0.0;
    }

    /// Advance the spring toward `target` over `dt` using full physics.
    pub fn advance(&mut self, spring: Spring, target: f32, dt: Duration) -> f32 {
        let (pos, vel) = spring.sample(self.position, self.velocity, target, dt.as_secs_f32());
        self.position = pos;
        self.velocity = vel;
        self.position
    }

    /// Advance toward `target`, snapping immediately under [`MotionPreference::Reduced`].
    pub fn advance_with_preference(
        &mut self,
        spring: Spring,
        target: f32,
        dt: Duration,
        motion: MotionPreference,
    ) -> f32 {
        if motion.is_reduced() {
            self.snap(target);
            return self.position;
        }
        self.advance(spring, target, dt)
    }

    /// Return `true` when position and velocity are within `epsilon` of `target`.
    #[must_use]
    pub fn is_settled(self, target: f32, epsilon: f32) -> bool {
        let eps = epsilon.abs();
        (self.position - target).abs() <= eps && self.velocity.abs() <= eps * 10.0
    }
}
