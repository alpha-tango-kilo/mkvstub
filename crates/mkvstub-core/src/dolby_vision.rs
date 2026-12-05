//! Dolby Vision's decoder configuration record, as Matroska stores it in a
//! track's `BlockAdditionMapping` (the same record as MP4's `dvcC` and
//! `dvvC` boxes).
//!
//! The fields follow ffmpeg's encoder (`libavcodec/dovi_rpuenc.c`) and its
//! Matroska muxer.

use bitstream_io::{BigEndian, BitWrite, BitWriter};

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
}
