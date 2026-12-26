//! Non-obscurable top-z steering badge and immediate human preemption contract.
//!
//! `cellblit` renders the trusted indicator last, outside application
//! clipping, and records immediate `steer -> watch` yield transitions with a
//! structured CFR custody event while keeping host lease issuance strictly in
//! L3 policy owners.

#![forbid(unsafe_code)]

use crate::cell::Cell;
use crate::color::Rgba;
use crate::renderer::Rect;
use crate::style::{Style, TextAttributes};

use super::blake3::blake3_hex;
use super::identity::{ProjectionError, SemanticNodeId, sanitize_untrusted_terminal_text};

/// Co-op custody role on a live Personal OS surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AttachRole {
    /// Human operator sovereign custody.
    Owner,
    /// Agent holds temporary steering custody (subject to instant human yield).
    Steer,
    /// Read-only observation custody; all mutations fail closed with exit `3`.
    Watch,
}

impl AttachRole {
    /// Canonical wire string (`"owner"`, `"steer"`, or `"watch"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Steer => "steer",
            Self::Watch => "watch",
        }
    }
}

/// Snapshot of current steering custody projected into `app.observe`.
#[derive(Clone, Debug, PartialEq)]
pub struct SteeringCustody {
    /// Authenticated agent callsign (for example `#agent-kestrel`).
    pub agent_callsign: String,
    /// Active duty name (for example `triage-worker`).
    pub duty: String,
    /// Lower confidence bound on agent trust (`τ_LCB ∈ [0.0, 1.0]`).
    pub tau_lcb: f64,
    /// Semantic zone root under custody.
    pub zone_id: SemanticNodeId,
    /// Monotonic custody epoch incremented on every yield or role change.
    pub custody_epoch: u64,
    /// Active attach role (`Steer` or `Watch` after preemption).
    pub role: AttachRole,
    /// Host-qualified job identifier kept alive across yield.
    pub job_id: String,
    /// Whether the underlying job remains alive (always `true` on preemption).
    pub job_alive: bool,
}

/// Result of attempting to fit the non-obscurable steering indicator into a
/// viewport; if it cannot fit, steering is suspended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SteeringPlacementStatus {
    /// The complete badge fits unobstructed at top z-order.
    Visible {
        /// Exact cell rectangle occupied by the top-z indicator.
        rect: Rect,
        /// Rendered non-color-dependent banner string.
        text: String,
    },
    /// Viewport dimensions are too small to display callsign, duty, and `τ_LCB`.
    /// Callers MUST suspend agent steering rather than allowing invisible control.
    SuspendedInsufficientViewport {
        /// Actual viewport `(width, height)` in cells.
        viewport: (u16, u16),
        /// Minimum columns needed to show the complete badge without truncation.
        min_width: u16,
        /// Minimum rows needed (`1`).
        min_height: u16,
    },
}

/// Trusted top-z steering badge composited last on [`crate::surface::SurfaceStack`]
/// outside all application layers and scissor clips.
#[derive(Clone, Debug, PartialEq)]
pub struct SteeringIndicator {
    agent_callsign: String,
    duty: String,
    tau_lcb: f64,
    zone_id: SemanticNodeId,
    banner: String,
}

impl SteeringIndicator {
    /// Validate metadata and build a top-z steering indicator.
    pub fn new(
        agent_callsign: impl Into<String>,
        duty: impl Into<String>,
        tau_lcb: f64,
        zone_id: SemanticNodeId,
    ) -> Result<Self, ProjectionError> {
        let callsign = sanitize_untrusted_terminal_text(&agent_callsign.into());
        let duty = sanitize_untrusted_terminal_text(&duty.into());
        if callsign.trim().is_empty() {
            return Err(ProjectionError::InvalidSteeringMetadata(
                "agent_callsign must not be empty".to_owned(),
            ));
        }
        if duty.trim().is_empty() {
            return Err(ProjectionError::InvalidSteeringMetadata(
                "duty must not be empty".to_owned(),
            ));
        }
        if !tau_lcb.is_finite() || !(0.0..=1.0).contains(&tau_lcb) {
            return Err(ProjectionError::InvalidSteeringMetadata(format!(
                "tau_lcb must be finite in [0.0, 1.0], got {tau_lcb}"
            )));
        }
        let banner = format!("[STEER: {callsign} | {duty} | tau_LCB={tau_lcb:.2}]");
        Ok(Self {
            agent_callsign: callsign,
            duty,
            tau_lcb,
            zone_id,
            banner,
        })
    }

    /// Authenticated agent callsign.
    #[must_use]
    pub fn agent_callsign(&self) -> &str {
        &self.agent_callsign
    }

    /// Declared agent duty.
    #[must_use]
    pub fn duty(&self) -> &str {
        &self.duty
    }

    /// Agent trust lower confidence bound `τ_LCB`.
    #[must_use]
    pub const fn tau_lcb(&self) -> f64 {
        self.tau_lcb
    }

    /// Steered semantic zone root.
    #[must_use]
    pub const fn zone_id(&self) -> &SemanticNodeId {
        &self.zone_id
    }

    /// Non-color-dependent banner text rendered at top z-order.
    #[must_use]
    pub fn banner(&self) -> &str {
        &self.banner
    }

    /// Check whether the complete indicator fits inside `(width, height)`.
    #[must_use]
    pub fn evaluate_viewport(&self, width: u16, height: u16) -> SteeringPlacementStatus {
        let min_width = u16::try_from(self.banner.chars().count()).unwrap_or(u16::MAX);
        if height == 0 || width < min_width {
            return SteeringPlacementStatus::SuspendedInsufficientViewport {
                viewport: (width, height),
                min_width,
                min_height: 1,
            };
        }
        let x = width.saturating_sub(min_width);
        SteeringPlacementStatus::Visible {
            rect: Rect::new(u32::from(x), 0, u32::from(min_width), 1),
            text: self.banner.clone(),
        }
    }

    /// Sample one top-z cell for `(x, y)` inside a viewport of `(width, height)`.
    ///
    /// Uses high-contrast foreground/background plus `BOLD | INVERSE` attributes
    /// and explicit bracketed text so the indicator remains readable in full
    /// color, 16-color, and `NO_COLOR` monochrome modes.
    #[must_use]
    pub fn sample_cell(&self, x: u16, y: u16, width: u16, height: u16) -> Option<Cell> {
        if y != 0 {
            return None;
        }
        let SteeringPlacementStatus::Visible { rect, .. } = self.evaluate_viewport(width, height)
        else {
            return None;
        };
        let x_u32 = u32::from(x);
        if x_u32 < rect.x || x_u32 >= rect.x.saturating_add(rect.width) {
            return None;
        }
        let offset = (x_u32 - rect.x) as usize;
        let ch = self.banner.chars().nth(offset)?;
        let style = Style::fg(Rgba::BLACK)
            .with_bg(Rgba::from_rgb_u8(255, 210, 64))
            .with_attributes(TextAttributes::BOLD | TextAttributes::INVERSE);
        Some(Cell::new(ch, style))
    }
}

/// Human input event that immediately preempts active agent `steer` custody.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreemptionTrigger {
    /// Human pressed `Esc` (yields unconditionally).
    EscapeKey,
    /// Human clicked inside the steered zone.
    PointerClick {
        /// Cell column of click.
        x: u32,
        /// Cell row of click.
        y: u32,
    },
    /// Human typed a key inside the steered zone.
    KeyInput {
        /// Key label or character.
        key: String,
    },
}

impl PreemptionTrigger {
    /// Short deterministic trigger label for CFR logging.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::EscapeKey => "escape".to_owned(),
            Self::PointerClick { x, y } => format!("click({x},{y})"),
            Self::KeyInput { key } => format!("key({})", sanitize_untrusted_terminal_text(key)),
        }
    }
}

/// Structured CFR custody audit record emitted immediately on human takeover.
#[derive(Clone, Debug, PartialEq)]
pub struct CfrCustodyEvent {
    /// Deterministic BLAKE3-derived CFR event identifier.
    pub cfr_id: String,
    /// Event kind (`"human_preemption"`).
    pub event_kind: &'static str,
    /// Agent callsign whose custody was preempted.
    pub agent_callsign: String,
    /// Agent duty at the time of preemption.
    pub duty: String,
    /// Agent trust score `τ_LCB` at the time of preemption.
    pub tau_lcb: f64,
    /// Previous role (`AttachRole::Steer`).
    pub previous_role: AttachRole,
    /// Resulting role (`AttachRole::Watch`).
    pub new_role: AttachRole,
    /// Incremented custody epoch invalidating all prior agent intents.
    pub custody_epoch: u64,
    /// Human input that triggered immediate yield.
    pub trigger: PreemptionTrigger,
    /// Host-qualified job identifier preserved alive.
    pub job_id: String,
    /// Confirms the job stayed alive after preemption.
    pub job_alive: bool,
}

/// L2 human-preemption custody tracker.
///
/// Tracks the active role and epoch for one steered zone, immediately yields
/// `Steer -> Watch` on human input, emits a [`CfrCustodyEvent`], and never
/// grants or re-escalates leases (re-granting `Steer` belongs strictly to the
/// L3 host lease broker).
#[derive(Clone, Debug, PartialEq)]
pub struct SteeringGate {
    custody: SteeringCustody,
}

impl SteeringGate {
    /// Initialize a gate for a surface currently under L3-authorized agent
    /// `steer` custody.
    pub fn new_steered(
        agent_callsign: impl Into<String>,
        duty: impl Into<String>,
        tau_lcb: f64,
        zone_id: SemanticNodeId,
        job_id: impl Into<String>,
    ) -> Result<Self, ProjectionError> {
        let indicator = SteeringIndicator::new(agent_callsign, duty, tau_lcb, zone_id.clone())?;
        let job_id = sanitize_untrusted_terminal_text(&job_id.into());
        if job_id.trim().is_empty() {
            return Err(ProjectionError::InvalidSteeringMetadata(
                "job_id must not be empty".to_owned(),
            ));
        }
        Ok(Self {
            custody: SteeringCustody {
                agent_callsign: indicator.agent_callsign().to_owned(),
                duty: indicator.duty().to_owned(),
                tau_lcb: indicator.tau_lcb(),
                zone_id,
                custody_epoch: 1,
                role: AttachRole::Steer,
                job_id,
                job_alive: true,
            },
        })
    }

    /// Active attach role (`Steer` or `Watch`).
    #[must_use]
    pub const fn role(&self) -> AttachRole {
        self.custody.role
    }

    /// Monotonic custody epoch.
    #[must_use]
    pub const fn custody_epoch(&self) -> u64 {
        self.custody.custody_epoch
    }

    /// Snapshot of current custody state for `app.observe`.
    #[must_use]
    pub fn custody(&self) -> SteeringCustody {
        self.custody.clone()
    }

    /// Build a [`SteeringIndicator`] while `Steer` is active, or `None` after
    /// preemption downgraded the surface to `Watch`.
    #[must_use]
    pub fn active_indicator(&self) -> Option<SteeringIndicator> {
        if self.custody.role != AttachRole::Steer {
            return None;
        }
        SteeringIndicator::new(
            self.custody.agent_callsign.clone(),
            self.custody.duty.clone(),
            self.custody.tau_lcb,
            self.custody.zone_id.clone(),
        )
        .ok()
    }

    /// Process a direct human input event.
    ///
    /// Pressing `Esc` anywhere, or clicking/typing inside the steered zone,
    /// immediately downgrades `AttachRole::Steer` to `AttachRole::Watch`,
    /// increments `custody_epoch`, keeps the job alive, and emits one
    /// [`CfrCustodyEvent`].
    pub fn on_human_input(
        &mut self,
        trigger: PreemptionTrigger,
        in_steered_zone: bool,
    ) -> Option<CfrCustodyEvent> {
        if self.custody.role != AttachRole::Steer {
            return None;
        }
        let preempts = matches!(trigger, PreemptionTrigger::EscapeKey) || in_steered_zone;
        if !preempts {
            return None;
        }
        let previous_role = self.custody.role;
        self.custody.role = AttachRole::Watch;
        self.custody.custody_epoch = self.custody.custody_epoch.saturating_add(1);
        let seed = format!(
            "cfr:preempt:{}:{}:{}:{}:{}",
            self.custody.agent_callsign,
            self.custody.duty,
            self.custody.job_id,
            self.custody.custody_epoch,
            trigger.label()
        );
        let cfr_id = format!("cfr-{}", &blake3_hex(seed.as_bytes())[..16]);
        Some(CfrCustodyEvent {
            cfr_id,
            event_kind: "human_preemption",
            agent_callsign: self.custody.agent_callsign.clone(),
            duty: self.custody.duty.clone(),
            tau_lcb: self.custody.tau_lcb,
            previous_role,
            new_role: self.custody.role,
            custody_epoch: self.custody.custody_epoch,
            trigger,
            job_id: self.custody.job_id.clone(),
            job_alive: self.custody.job_alive,
        })
    }
}
