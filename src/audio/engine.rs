//! Deterministic audio mixer: sounds, voices, groups, master mix, level
//! meters, and the mix tap. Pure `std` — no device types.
//!
//! Gain composition matches the upstream engine: each mixed sample is
//! `sample * voice_volume * group_volume * master_volume`. The final mix is
//! clamped to `[-1.0, 1.0]` here. Upstream clamps only its mono fold-down, so
//! its stereo mix, its peak level, and its tap keep louder samples.

mod mixer;

pub use mixer::{
    AudioEngine, DEFAULT_SAMPLE_RATE, EngineStats, GroupId, LevelMeter, MAX_VOICES, PlayOptions,
    SoundId, VoiceId,
};

#[cfg(test)]
mod tests;
