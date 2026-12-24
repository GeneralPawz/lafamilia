//! Photos: immutable files that a space keeps under the lowercase hex
//! SHA-256 of their bytes. A record mentions a photo by that name, in a
//! field `photo` (one hash, or empty) or `photos` (a list of them).

/// Where the photos are: `/v1/spaces/{space}/blobs/{hash}`. `PUT` stores,
/// `GET` reads and `HEAD` asks whether the server has it.
pub mod blob_paths {
    pub const SPACES: &str = "/v1/spaces";
    pub const BLOBS_SUFFIX: &str = "/blobs";
}

/// The most a photo may weigh. The apps scale a picture down before.
pub const MAX_BLOB_BYTES: usize = 8 * 1024 * 1024;

/// What a household may keep in photos, in megabytes, unless the server's
/// administrator says otherwise (`blob_quota_mb`).
pub const DEFAULT_BLOB_QUOTA_MB: u64 = 2048;

/// How long a photo that no live record mentions is kept, in seconds.
pub const BLOB_GRACE_SECONDS: i64 = 30 * 24 * 60 * 60;

/// Whether `text` is the name of a photo: 64 lowercase hex digits.
pub fn is_blob_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The media type of a photo, read from its first bytes and never from
/// what somebody claims. Only JPEG, PNG and WebP are photos.
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// How many bytes [`sniff_image`] needs to decide.
pub const SNIFF_BYTES: usize = 12;

/// Bytes as lowercase hex: a photo's name, from its SHA-256.
pub fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_is_64_lowercase_hex_digits() {
        assert!(is_blob_hash(&"a".repeat(64)));
        assert!(!is_blob_hash(&"A".repeat(64)));
        assert!(!is_blob_hash(&"a".repeat(63)));
        assert!(!is_blob_hash(&format!("{}g", "a".repeat(63))));
        assert!(!is_blob_hash("../../etc/passwd"));
    }

    #[test]
    fn only_jpeg_png_and_webp_are_photos() {
        assert_eq!(
            sniff_image(&[0xff, 0xd8, 0xff, 0xe0, 0]),
            Some("image/jpeg")
        );
        assert_eq!(sniff_image(b"\x89PNG\r\n\x1a\n\0\0"), Some("image/png"));
        assert_eq!(sniff_image(b"RIFF\x01\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_image(b"RIFF\x01\0\0\0WAVEfmt "), None);
        assert_eq!(sniff_image(b"GIF89a......"), None);
        assert_eq!(sniff_image(b"<svg xmlns=\"\"></svg>"), None);
        assert_eq!(sniff_image(b""), None);
    }
}
