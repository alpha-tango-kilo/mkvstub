//! Default values for everything a spec may leave out.
//!
//! Most are serde defaults on the spec fields, paired with a predicate that
//! leaves the field out when writing a spec. The rest depend on other fields
//! or on a track's position, and are applied when the spec is resolved.

/// The language of a track that doesn't give one.
pub(crate) fn track_language() -> String {
    "und".to_owned()
}

/// Whether a track language is the default.
pub(crate) fn is_track_language(lang: &str) -> bool {
    lang == "und"
}

/// The language of an explicit-form tag that doesn't give one.
pub(crate) fn tag_language() -> String {
    "und".to_owned()
}

/// Whether a tag language is the default.
pub(crate) fn is_tag_language(lang: &str) -> bool {
    lang == "und"
}

/// Video width in pixels.
pub(crate) const fn width() -> u32 {
    1920
}

/// Whether a width is the default.
pub(crate) const fn is_width(width: &u32) -> bool {
    *width == self::width()
}

/// Video height in pixels.
pub(crate) const fn height() -> u32 {
    1080
}

/// Whether a height is the default.
pub(crate) const fn is_height(height: &u32) -> bool {
    *height == self::height()
}

/// Whether a value equals its type's default, e.g. `forced = false`.
pub(crate) fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Audio channel count, used when neither channels nor a layout is given.
pub const CHANNELS: u8 = 2;

/// Audio sample rate in Hz.
pub const SAMPLE_RATE: u32 = 48_000;
