//! Typed codec parameters: profiles and levels.
//!
//! Specs give these as strings, since which values are valid depends on the
//! codec. Each codec's parameters are parsed here when the spec is resolved.

use std::{fmt, str::FromStr};

use thiserror::Error;

use crate::spec::HevcTier;

/// A profile or level that isn't valid for its codec.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("unknown {codec} {param} {value:?} (expected one of: {expected})")]
pub struct UnknownParam {
    /// The codec, e.g. `avc`.
    pub codec: &'static str,
    /// Which parameter, e.g. `level`.
    pub param: &'static str,
    /// The value as given.
    pub value: String,
    /// The valid values, comma-separated.
    pub expected: String,
}

/// Declares a parameter enum with its spec names, `Display` and `FromStr`.
/// Mark the default value with `#[default]`.
macro_rules! param {
    (
        $(#[$doc:meta])*
        $name:ident, $codec:literal, $param:literal {
            $($(#[$variant_doc:meta])* $variant:ident = $spec:literal,)+
        }
    ) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$variant_doc])* $variant,)+
        }

        impl $name {
            /// Every value, in order.
            pub const ALL: &[Self] = &[$(Self::$variant,)+];

            /// The spec name.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $spec,)+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.name())
            }
        }

        impl FromStr for $name {
            type Err = UnknownParam;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::ALL
                    .iter()
                    .copied()
                    .find(|value| value.name() == s)
                    .ok_or_else(|| UnknownParam {
                        codec: $codec,
                        param: $param,
                        value: s.to_owned(),
                        expected: Self::ALL
                            .iter()
                            .map(|value| value.name())
                            .collect::<Vec<_>>()
                            .join(", "),
                    })
            }
        }
    };
}

param! {
    /// An H.264 profile.
    AvcProfile, "avc", "profile" {
        /// Baseline.
        Baseline = "baseline",
        /// Main.
        Main = "main",
        /// High, the default.
        #[default]
        High = "high",
    }
}

param! {
    /// An H.264 level, named as in the standard's Table A-1.
    AvcLevel, "avc", "level" {
        /// Level 1.
        L1 = "1",
        /// Level 1b.
        L1b = "1b",
        /// Level 1.1.
        L1_1 = "1.1",
        /// Level 1.2.
        L1_2 = "1.2",
        /// Level 1.3.
        L1_3 = "1.3",
        /// Level 2.
        L2 = "2",
        /// Level 2.1.
        L2_1 = "2.1",
        /// Level 2.2.
        L2_2 = "2.2",
        /// Level 3.
        L3 = "3",
        /// Level 3.1.
        L3_1 = "3.1",
        /// Level 3.2.
        L3_2 = "3.2",
        /// Level 4, the default.
        #[default]
        L4 = "4",
        /// Level 4.1.
        L4_1 = "4.1",
        /// Level 4.2.
        L4_2 = "4.2",
        /// Level 5.
        L5 = "5",
        /// Level 5.1.
        L5_1 = "5.1",
        /// Level 5.2.
        L5_2 = "5.2",
        /// Level 6.
        L6 = "6",
        /// Level 6.1.
        L6_1 = "6.1",
        /// Level 6.2.
        L6_2 = "6.2",
    }
}

param! {
    /// An H.265 profile.
    HevcProfile, "hevc", "profile" {
        /// Main: 8-bit 4:2:0, the default.
        #[default]
        Main = "main",
        /// Main 10: 10-bit 4:2:0.
        Main10 = "main10",
    }
}

param! {
    /// An H.265 level, named as in the standard's Table A.8.
    HevcLevel, "hevc", "level" {
        /// Level 1.
        L1 = "1",
        /// Level 2.
        L2 = "2",
        /// Level 2.1.
        L2_1 = "2.1",
        /// Level 3.
        L3 = "3",
        /// Level 3.1.
        L3_1 = "3.1",
        /// Level 4, the default.
        #[default]
        L4 = "4",
        /// Level 4.1.
        L4_1 = "4.1",
        /// Level 5.
        L5 = "5",
        /// Level 5.1.
        L5_1 = "5.1",
        /// Level 5.2.
        L5_2 = "5.2",
        /// Level 6.
        L6 = "6",
        /// Level 6.1.
        L6_1 = "6.1",
        /// Level 6.2.
        L6_2 = "6.2",
    }
}

impl HevcLevel {
    /// Whether the level has a high tier: levels 4 and above.
    pub const fn has_high_tier(self) -> bool {
        !matches!(
            self,
            Self::L1 | Self::L2 | Self::L2_1 | Self::L3 | Self::L3_1
        )
    }
}

param! {
    /// An AV1 profile.
    Av1Profile, "av1", "profile" {
        /// Main: 8- or 10-bit 4:2:0, the default.
        #[default]
        Main = "main",
    }
}

param! {
    /// An AV1 level, named as in the standard's Annex A. Levels without a
    /// definition there (2.2, 2.3, 3.2, 3.3, 4.2, 4.3 and 7.x) are left out.
    Av1Level, "av1", "level" {
        /// Level 2.0.
        L2_0 = "2.0",
        /// Level 2.1.
        L2_1 = "2.1",
        /// Level 3.0.
        L3_0 = "3.0",
        /// Level 3.1.
        L3_1 = "3.1",
        /// Level 4.0, the default.
        #[default]
        L4_0 = "4.0",
        /// Level 4.1.
        L4_1 = "4.1",
        /// Level 5.0.
        L5_0 = "5.0",
        /// Level 5.1.
        L5_1 = "5.1",
        /// Level 5.2.
        L5_2 = "5.2",
        /// Level 5.3.
        L5_3 = "5.3",
        /// Level 6.0.
        L6_0 = "6.0",
        /// Level 6.1.
        L6_1 = "6.1",
        /// Level 6.2.
        L6_2 = "6.2",
        /// Level 6.3.
        L6_3 = "6.3",
    }
}

/// A track's codec parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodecParams {
    /// The codec has no parameters.
    None,
    /// H.264 parameters.
    Avc {
        /// The profile.
        profile: AvcProfile,
        /// The level.
        level: AvcLevel,
    },
    /// H.265 parameters.
    Hevc {
        /// The profile.
        profile: HevcProfile,
        /// The tier.
        tier: HevcTier,
        /// The level.
        level: HevcLevel,
    },
    /// AV1 parameters.
    Av1 {
        /// The profile.
        profile: Av1Profile,
        /// The level.
        level: Av1Level,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for profile in AvcProfile::ALL {
            assert_eq!(profile.name().parse(), Ok(*profile));
        }
        for level in AvcLevel::ALL {
            assert_eq!(level.name().parse(), Ok(*level));
        }
    }

    #[test]
    fn hevc_names_round_trip() {
        for profile in HevcProfile::ALL {
            assert_eq!(profile.name().parse(), Ok(*profile));
        }
        for level in HevcLevel::ALL {
            assert_eq!(level.name().parse(), Ok(*level));
        }
        assert!(HevcLevel::L4.has_high_tier());
        assert!(!HevcLevel::L3_1.has_high_tier());
    }

    #[test]
    fn av1_names_round_trip() {
        for profile in Av1Profile::ALL {
            assert_eq!(profile.name().parse(), Ok(*profile));
        }
        for level in Av1Level::ALL {
            assert_eq!(level.name().parse(), Ok(*level));
        }
        assert!("4".parse::<Av1Level>().is_err());
        assert!("high".parse::<Av1Profile>().is_err());
    }

    #[test]
    fn defaults() {
        assert_eq!(AvcProfile::default(), AvcProfile::High);
        assert_eq!(AvcLevel::default(), AvcLevel::L4);
    }

    #[test]
    fn unknown_values_list_the_valid_ones() {
        let err = "4.0".parse::<AvcLevel>().unwrap_err();
        assert_eq!(
            err.to_string(),
            "unknown avc level \"4.0\" (expected one of: 1, 1b, 1.1, 1.2, \
             1.3, 2, 2.1, 2.2, 3, 3.1, 3.2, 4, 4.1, 4.2, 5, 5.1, 5.2, 6, 6.1, \
             6.2)"
        );
        assert!("high10".parse::<AvcProfile>().is_err());
    }
}
