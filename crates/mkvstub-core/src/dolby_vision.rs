//! Dolby Vision: the decoder configuration record, as Matroska stores it in
//! a track's `BlockAdditionMapping` (the same record as MP4's `dvcC` and
//! `dvvC` boxes), and each frame's metadata, its RPU.
//!
//! The record's fields follow ffmpeg's encoder (`libavcodec/dovi_rpuenc.c`)
//! and its Matroska muxer. The dolby_vision crate (from dovi_tool) generates
//! the RPUs.

use bitstream_io::{BigEndian, BitRead, BitReader, BitWrite, BitWriter};
use dolby_vision::rpu::{
    dovi_rpu::DoviRpu,
    generate::{GenerateConfig, GenerateProfile, VideoShot},
};
use thiserror::Error;

use crate::{resolve::Video, spec::DvProfile};

/// The `BlockAddIDName` ffmpeg and mkvmerge write.
pub(crate) const NAME: &str = "Dolby Vision configuration";

/// The `BlockAddIDType`: the record's MP4 box name as a big-endian integer,
/// `dvcC` for profiles up to 7 and `dvvC` for 8 to 10.
pub(crate) fn block_add_id_type(profile: DvProfile) -> u64 {
    let name = if profile.profile() <= 7 {
        b"dvcC"
    } else {
        b"dvvC"
    };
    u32::from_be_bytes(*name).into()
}

/// Whether a `BlockAddIDType` holds a Dolby Vision configuration record:
/// `dvcC`, `dvvC`, or `dvwC` (profile 20's, for MV-HEVC).
pub(crate) fn is_configuration(block_add_id_type: u64) -> bool {
    [b"dvcC", b"dvvC", b"dvwC"]
        .into_iter()
        .any(|name| u64::from(u32::from_be_bytes(*name)) == block_add_id_type)
}

/// A Dolby Vision configuration record that doesn't give a profile mkvstub
/// knows.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RecordError {
    /// The record is too short to hold a profile.
    #[error("the configuration record is truncated")]
    Truncated,
    /// The profile isn't one mkvstub knows.
    #[error(
        "profile {profile} with base-layer compatibility {compatibility_id} \
         isn't one mkvstub knows"
    )]
    UnknownProfile {
        /// `dv_profile`.
        profile: u8,
        /// `dv_bl_signal_compatibility_id`.
        compatibility_id: u8,
    },
}

/// The profile a configuration record gives. Profiles 5, 7 and 9 have one
/// compatibility each, so theirs isn't checked.
pub(crate) fn profile(record: &[u8]) -> Result<DvProfile, RecordError> {
    let mut r = BitReader::endian(record, BigEndian);
    let (profile, compatibility_id) = (|| -> std::io::Result<(u8, u8)> {
        r.skip(16)?; // dv_version_major, dv_version_minor
        let profile = r.read::<7, u8>()?;
        r.skip(9)?; // dv_level, rpu, el and bl present flags
        Ok((profile, r.read::<4, u8>()?))
    })()
    .map_err(|_| RecordError::Truncated)?;
    DvProfile::ALL
        .into_iter()
        .find(|known| {
            known.profile() == profile
                && (matches!(profile, 5 | 7 | 9)
                    || known.compatibility_id() == compatibility_id)
        })
        .ok_or(RecordError::UnknownProfile {
            profile,
            compatibility_id,
        })
}

/// The Dolby Vision levels: for each, the most pixels per second and the
/// widest picture, from ffmpeg's `dv_levels` table. Level 1 is first.
const LEVELS: [(u64, u32); 13] = [
    (1280 * 720 * 24, 1280),
    (1280 * 720 * 30, 1280),
    (1920 * 1080 * 24, 1920),
    (1920 * 1080 * 30, 2560),
    (1920 * 1080 * 60, 3840),
    (3840 * 2160 * 24, 3840),
    (3840 * 2160 * 30, 3840),
    (3840 * 2160 * 48, 3840),
    (3840 * 2160 * 60, 3840),
    (3840 * 2160 * 120, 3840),
    (3840 * 2160 * 120, 7680),
    (7680 * 4320 * 60, 7680),
    (7680 * 4320 * 120, 7680),
];

/// The lowest level that fits the video's pixel rate and width. Like
/// ffmpeg, video beyond every level gets the highest.
fn level(video: &Video) -> u8 {
    let pixels = u64::from(video.width) * u64::from(video.height);
    let per_second = pixels * u64::from(video.frame_rate.numerator())
        / u64::from(video.frame_rate.denominator());
    let index = LEVELS
        .iter()
        .position(|&(rate, width)| per_second <= rate && video.width <= width)
        .unwrap_or(LEVELS.len() - 1);
    u8::try_from(index + 1).expect("13 levels")
}

/// The 24-byte decoder configuration record for a video track.
pub(crate) fn configuration_record(
    profile: DvProfile,
    video: &Video,
) -> Vec<u8> {
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        w.write::<8, u8>(1)?; // dv_version_major
        w.write::<8, u8>(0)?; // dv_version_minor
        w.write::<7, u8>(profile.profile())?;
        w.write::<6, u8>(level(video))?;
        w.write_bit(true)?; // rpu_present_flag
        // Profile 7's enhancement layer, as on UHD Blu-ray.
        w.write_bit(profile == DvProfile::P7)?; // el_present_flag
        w.write_bit(true)?; // bl_present_flag
        w.write::<4, u8>(profile.compatibility_id())?;
        w.write::<2, u8>(0)?; // dv_md_compression: none
        w.write::<26, u32>(0)?; // reserved
        w.write_bytes(&[0; 16]) // reserved
    })()
    .expect("writing to memory");
    w.into_writer()
}

/// The RPUs dolby_vision can generate for a profile: profile 5's (IPT, no
/// fallback), 8.1's (HDR10) and 8.4's (HLG), which profile 10's variants
/// share. It has none for 7, 8.2, 9 or 10.2.
const fn generated(profile: DvProfile) -> Option<GenerateProfile> {
    match profile {
        DvProfile::P5 | DvProfile::P10_0 => Some(GenerateProfile::Profile5),
        DvProfile::P8_1 | DvProfile::P10_1 => Some(GenerateProfile::Profile81),
        DvProfile::P8_4 | DvProfile::P10_4 => Some(GenerateProfile::Profile84),
        DvProfile::P7 | DvProfile::P8_2 | DvProfile::P9 | DvProfile::P10_2 => {
            None
        },
    }
}

/// An RPU for each of a video track's frames, with dolby_vision's default
/// metadata (a 1000-nit mastering display); none without Dolby Vision or
/// for a profile it can't generate.
fn rpus(video: &Video, frames: usize) -> Vec<DoviRpu> {
    let Some(profile) = video.dv_profile.and_then(generated) else {
        return Vec::new();
    };
    GenerateConfig {
        profile,
        length: frames,
        // One shot: a single scene.
        shots: vec![VideoShot {
            duration: frames,
            ..VideoShot::default()
        }],
        ..GenerateConfig::default()
    }
    .generate_rpu_list()
    .expect("dolby_vision generates RPUs for its own profiles")
}

/// Each frame's RPU as an HEVC NAL unit of type 62 (unspecified), escaped.
pub(crate) fn hevc_nal_units(video: &Video, frames: usize) -> Vec<Vec<u8>> {
    rpus(video, frames)
        .iter()
        .map(|rpu| rpu.write_hevc_unspec62_nalu().expect("RPUs encode"))
        .collect()
}

/// Each frame's RPU as the payload of an AV1 ITU-T T.35 metadata OBU,
/// from its country code on.
pub(crate) fn av1_t35_payloads(video: &Video, frames: usize) -> Vec<Vec<u8>> {
    rpus(video, frames)
        .iter()
        .map(|rpu| {
            rpu.write_av1_rpu_metadata_obu_t35_complete()
                .expect("RPUs encode")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(width: u32, height: u32, frame_rate: &str) -> Video {
        Video {
            width,
            height,
            frame_rate: frame_rate.parse().unwrap(),
            ..Video::default()
        }
    }

    #[test]
    fn levels_fit_the_pixel_rate_and_width() {
        assert_eq!(level(&video(1280, 720, "24")), 1);
        assert_eq!(level(&video(1920, 1080, "24000/1001")), 3);
        assert_eq!(level(&video(1920, 1080, "24")), 3);
        assert_eq!(level(&video(1920, 1080, "25")), 4);
        // Narrow enough for level 1's rate, too wide for its width.
        assert_eq!(level(&video(1920, 16, "24")), 3);
        assert_eq!(level(&video(3840, 2160, "60000/1001")), 9);
        // 8K at 24 fps has level 10's rate, but needs level 11's width.
        assert_eq!(level(&video(7680, 4320, "24")), 11);
        assert_eq!(level(&video(7680, 4320, "60")), 12);
        assert_eq!(level(&video(16384, 16384, "120")), 13);
    }

    #[test]
    fn records() {
        let video = video(1920, 1080, "24000/1001");
        let record = configuration_record(DvProfile::P8_1, &video);
        assert_eq!(record.len(), 24);
        // 1.0, then profile 8 in 7 bits, level 3 in 6, flags rpu, no el,
        // bl, compatibility 1.
        assert_eq!(&record[..5], &[
            1,
            0,
            0b0001_0000,
            0b0001_1101,
            0b0001_0000
        ]);
        let record = configuration_record(DvProfile::P7, &video);
        assert_eq!(record[3], 0b0001_1111);
        assert_eq!(record[4] >> 4, 6);
        assert_eq!(block_add_id_type(DvProfile::P7), 0x6476_6343);
        assert_eq!(block_add_id_type(DvProfile::P10_1), 0x6476_7643);
    }

    #[test]
    fn records_give_their_profiles_back() {
        let video = video(1920, 1080, "24");
        for known in DvProfile::ALL {
            let record = configuration_record(known, &video);
            assert_eq!(profile(&record), Ok(known));
            assert!(is_configuration(block_add_id_type(known)));
        }
        // Profile 8 with no compatible base layer isn't a profile.
        let mut record = configuration_record(DvProfile::P8_1, &video);
        record[4] &= 0x0F;
        assert_eq!(
            profile(&record),
            Err(RecordError::UnknownProfile {
                profile: 8,
                compatibility_id: 0
            })
        );
        assert_eq!(profile(&record[..3]), Err(RecordError::Truncated));
        assert!(!is_configuration(0));
    }

    #[test]
    fn rpus_for_the_profiles_dolby_vision_generates() {
        let with = |profile| Video {
            dv_profile: Some(profile),
            ..Video::default()
        };
        for profile in [DvProfile::P5, DvProfile::P8_1, DvProfile::P8_4] {
            let nal_units = hevc_nal_units(&with(profile), 2);
            assert_eq!(nal_units.len(), 2, "{profile}");
            // NAL unit type 62, then the RPU's 0x19 prefix.
            assert_eq!(&nal_units[0][..3], &[0x7C, 0x01, 0x19]);
        }
        for profile in [DvProfile::P10_0, DvProfile::P10_1, DvProfile::P10_4] {
            let payloads = av1_t35_payloads(&with(profile), 2);
            assert_eq!(payloads.len(), 2, "{profile}");
            // The United States' country code, then Dolby's provider code.
            assert_eq!(&payloads[0][..3], &[0xB5, 0x00, 0x3B]);
        }
        for profile in [DvProfile::P7, DvProfile::P8_2, DvProfile::P9] {
            assert!(hevc_nal_units(&with(profile), 2).is_empty(), "{profile}");
        }
        assert!(hevc_nal_units(&Video::default(), 2).is_empty());
    }
}
