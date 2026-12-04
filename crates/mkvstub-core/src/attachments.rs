//! Stub content for attachments.
//!
//! Attachments carry no user data, but ffmpeg and mkvmerge ignore empty
//! ones, so every attachment gets a stub. ffmpeg decodes four image types as
//! cover art; those get a valid 1x1 image, and everything else gets a single
//! zero byte.
//!
//! The images are committed in `assets/attachments/`; its README explains
//! why real images are needed and how each was made.

/// The stub content for an attachment of the given media type.
pub(crate) fn stub(content_type: &str) -> &'static [u8] {
    // ffmpeg's image types (`ff_mkv_image_mime_tags`). ffmpeg compares only
    // the length of its own entry, so `image/png; charset=binary` is also
    // decoded as a PNG; matching by prefix gives those an image too.
    if content_type.starts_with("image/gif") {
        include_bytes!("../assets/attachments/stub.gif")
    } else if content_type.starts_with("image/jpeg") {
        include_bytes!("../assets/attachments/stub.jpg")
    } else if content_type.starts_with("image/png") {
        include_bytes!("../assets/attachments/stub.png")
    } else if content_type.starts_with("image/tiff") {
        include_bytes!("../assets/attachments/stub.tif")
    } else {
        // ffmpeg and mkvmerge skip empty attachments.
        &[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_types_get_an_image() {
        assert!(stub("image/png").starts_with(b"\x89PNG"));
        assert!(stub("image/gif").starts_with(b"GIF8"));
        assert!(stub("image/jpeg").starts_with(&[0xFF, 0xD8]));
        assert!(stub("image/tiff").starts_with(b"II*\0"));
        assert!(stub("image/png; charset=binary").starts_with(b"\x89PNG"));
    }

    #[test]
    fn other_types_get_one_byte() {
        for content_type in
            ["font/ttf", "image/webp", "image/jpg", "text/plain"]
        {
            assert_eq!(stub(content_type), [0], "{content_type}");
        }
    }
}
