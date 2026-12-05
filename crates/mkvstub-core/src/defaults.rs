//! Default values for everything a spec may leave out. They're applied when
//! the spec is resolved; some depend on other fields or on a track's
//! position, and are worked out there.

/// The language of a track or tag that doesn't give one.
pub const LANGUAGE: &str = "und";

/// Video width in pixels.
pub const WIDTH: u32 = 1920;

/// Video height in pixels.
pub const HEIGHT: u32 = 1080;

/// Audio channel count, used when neither channels nor a layout is given.
pub const CHANNELS: u8 = 2;

/// Audio sample rate in Hz.
pub const SAMPLE_RATE: u32 = 48_000;
