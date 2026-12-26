//! Easing curves for timeline animations.
//!
//! [`Easing`] names the sixteen curves of upstream `EasingFunctions`
//! (`animation/Timeline.ts:70-111`). [`Easing::apply`] evaluates a curve with
//! the same floating-point operations, in the same order, as the upstream
//! function of that name.

use std::f64::consts::PI;

/// Overshoot of the `back` curves. Upstream passes no other value, because a
/// timeline calls each curve with the progress alone.
const BACK_OVERSHOOT: f64 = 1.701_58;

/// An easing curve, as upstream `EasingFunctions` names it.
///
/// A curve maps linear progress in `0..=1` to eased progress. Every curve maps
/// 0 to 0 and 1 to 1; the `back` and `elastic` curves leave `0..=1` in between.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Easing {
    /// Upstream `"linear"`: progress unchanged. The default.
    #[default]
    Linear,
    /// Upstream `"inQuad"`.
    InQuad,
    /// Upstream `"outQuad"`.
    OutQuad,
    /// Upstream `"inOutQuad"`.
    InOutQuad,
    /// Upstream `"inExpo"`.
    InExpo,
    /// Upstream `"outExpo"`.
    OutExpo,
    /// Upstream `"inOutSine"`.
    InOutSine,
    /// Upstream `"outBounce"`.
    OutBounce,
    /// Upstream `"outElastic"`.
    OutElastic,
    /// Upstream `"inBounce"`.
    InBounce,
    /// Upstream `"inCirc"`.
    InCirc,
    /// Upstream `"outCirc"`.
    OutCirc,
    /// Upstream `"inOutCirc"`.
    InOutCirc,
    /// Upstream `"inBack"`.
    InBack,
    /// Upstream `"outBack"`.
    OutBack,
    /// Upstream `"inOutBack"`.
    InOutBack,
}

impl Easing {
    /// Every curve, in upstream declaration order.
    pub const ALL: [Self; 16] = [
        Self::Linear,
        Self::InQuad,
        Self::OutQuad,
        Self::InOutQuad,
        Self::InExpo,
        Self::OutExpo,
        Self::InOutSine,
        Self::OutBounce,
        Self::OutElastic,
        Self::InBounce,
        Self::InCirc,
        Self::OutCirc,
        Self::InOutCirc,
        Self::InBack,
        Self::OutBack,
        Self::InOutBack,
    ];

    /// The upstream name, such as `"inOutQuad"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::InQuad => "inQuad",
            Self::OutQuad => "outQuad",
            Self::InOutQuad => "inOutQuad",
            Self::InExpo => "inExpo",
            Self::OutExpo => "outExpo",
            Self::InOutSine => "inOutSine",
            Self::OutBounce => "outBounce",
            Self::OutElastic => "outElastic",
            Self::InBounce => "inBounce",
            Self::InCirc => "inCirc",
            Self::OutCirc => "outCirc",
            Self::InOutCirc => "inOutCirc",
            Self::InBack => "inBack",
            Self::OutBack => "outBack",
            Self::InOutBack => "inOutBack",
        }
    }

    /// The curve with the upstream name `name`, or `None` for any other string.
    ///
    /// Upstream falls back to `"linear"` when a timeline item names an unknown
    /// curve; a caller that wants that behavior uses
    /// `Easing::from_name(name).unwrap_or_default()`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|easing| easing.as_str() == name)
    }

    /// Evaluate the curve at linear progress `t`.
    ///
    /// The result is the one the upstream function of the same name returns
    /// for `t`, including outside `0..=1` and for `NaN`. A timeline clamps the
    /// progress to `0..=1` before it calls this.
    #[must_use]
    #[expect(
        clippy::float_cmp,
        reason = "upstream compares with === 1, and a margin would change the result near 1"
    )]
    pub fn apply(self, t: f64) -> f64 {
        match self {
            Self::Linear => t,
            Self::InQuad => t * t,
            Self::OutQuad => t * (2.0 - t),
            Self::InOutQuad => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    -1.0 + (4.0 - 2.0 * t) * t
                }
            }
            Self::InExpo => {
                if t == 0.0 {
                    0.0
                } else {
                    2.0_f64.powf(10.0 * (t - 1.0))
                }
            }
            Self::OutExpo => {
                if t == 1.0 {
                    1.0
                } else {
                    1.0 - 2.0_f64.powf(-10.0 * t)
                }
            }
            Self::InOutSine => -((PI * t).cos() - 1.0) / 2.0,
            Self::OutBounce => out_bounce(t),
            Self::OutElastic => {
                let c4 = (2.0 * PI) / 3.0;
                if t == 0.0 {
                    0.0
                } else if t == 1.0 {
                    1.0
                } else {
                    2.0_f64.powf(-10.0 * t) * ((t * 10.0 - 0.75) * c4).sin() + 1.0
                }
            }
            Self::InBounce => 1.0 - out_bounce(1.0 - t),
            Self::InCirc => 1.0 - (1.0 - t * t).sqrt(),
            Self::OutCirc => (1.0 - (t - 1.0).powf(2.0)).sqrt(),
            Self::InOutCirc => {
                let t = t * 2.0;
                if t < 1.0 {
                    -0.5 * ((1.0 - t * t).sqrt() - 1.0)
                } else {
                    let t = t - 2.0;
                    f64::midpoint((1.0 - t * t).sqrt(), 1.0)
                }
            }
            Self::InBack => {
                let s = BACK_OVERSHOOT;
                t * t * ((s + 1.0) * t - s)
            }
            Self::OutBack => {
                let s = BACK_OVERSHOOT;
                let t = t - 1.0;
                t * t * ((s + 1.0) * t + s) + 1.0
            }
            Self::InOutBack => {
                let s = BACK_OVERSHOOT * 1.525;
                let t = t * 2.0;
                if t < 1.0 {
                    0.5 * (t * t * ((s + 1.0) * t - s))
                } else {
                    let t = t - 2.0;
                    f64::midpoint(t * t * ((s + 1.0) * t + s), 2.0)
                }
            }
        }
    }
}

/// Upstream `outBounce`, shared with `inBounce`.
fn out_bounce(t: f64) -> f64 {
    let n1 = 7.5625;
    let d1 = 2.75;
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        let t = t - 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        let t = t - 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / d1;
        n1 * t * t + 0.984_375
    }
}
