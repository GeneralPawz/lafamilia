//! The pieces every format shares: the length-prefixed context, randomness,
//! base64url, padding and the XChaCha20-Poly1305 box.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::CryptoError;

/// The version byte every envelope starts with.
pub(crate) const VERSION: u8 = 1;
pub(crate) const NONCE: usize = 24;
pub(crate) const TAG: usize = 16;
/// The padded plaintext sizes: 1 KiB up to 32 KiB.
pub(crate) const CLASSES: [usize; 6] = [1024, 2048, 4096, 8192, 16384, 32768];

/// `ctx(a, b, ...)`: for each part a u16 big-endian length, then the bytes.
/// A part longer than 65535 bytes is a [`CryptoError::Format`].
pub(crate) fn ctx(parts: &[&[u8]]) -> Result<Vec<u8>, CryptoError> {
    let mut out = Vec::with_capacity(parts.iter().map(|p| p.len() + 2).sum());
    for part in parts {
        let len = u16::try_from(part.len()).map_err(|_| CryptoError::Format)?;
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(part);
    }
    Ok(out)
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N], CryptoError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| CryptoError::Random)?;
    Ok(bytes)
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn unb64(text: &str) -> Result<Vec<u8>, CryptoError> {
    URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| CryptoError::Format)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The plaintext, `80`, then zeros up to the next padding class.
pub(crate) fn pad(plain: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let class = CLASSES
        .into_iter()
        .find(|class| plain.len() < *class)
        .ok_or(CryptoError::TooLarge)?;
    let mut out = Zeroizing::new(Vec::with_capacity(class));
    out.extend_from_slice(plain);
    out.push(0x80);
    out.resize(class, 0);
    Ok(out)
}

/// Undoes [`pad`]. Only called on authenticated plaintext, so a missing
/// marker means the sender broke the format.
pub(crate) fn unpad(mut padded: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let end = padded
        .iter()
        .rposition(|b| *b != 0)
        .ok_or(CryptoError::Format)?;
    if padded[end] != 0x80 {
        return Err(CryptoError::Format);
    }
    padded.truncate(end);
    Ok(padded)
}

/// Whether `len` is a sealed padded body: a padding class plus the tag.
pub(crate) fn is_padded_len(len: usize) -> bool {
    CLASSES.iter().any(|class| class + TAG == len)
}

pub(crate) fn box_seal(
    key: &[u8; 32],
    nonce: [u8; NONCE],
    aad: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad })
        .map_err(|_| CryptoError::Format)
}

pub(crate) fn box_open(
    key: &[u8; 32],
    nonce: &[u8],
    aad: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let nonce = XNonce::try_from(nonce).map_err(|_| CryptoError::Format)?;
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(&nonce, Payload { msg: sealed, aad })
        .map(Zeroizing::new)
        .map_err(|_| CryptoError::Open)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_round_trips_and_picks_the_class() {
        for (len, class) in [(0, 1024), (1023, 1024), (1024, 2048), (32767, 32768)] {
            let plain = vec![7u8; len];
            let padded = pad(&plain).unwrap();
            assert_eq!(padded.len(), class);
            assert_eq!(*unpad(padded).unwrap(), plain);
        }
        assert_eq!(pad(&vec![1; 32768]).unwrap_err(), CryptoError::TooLarge);
    }

    #[test]
    fn unpadding_without_a_marker_is_refused() {
        assert_eq!(
            unpad(Zeroizing::new(vec![0; 1024])).unwrap_err(),
            CryptoError::Format
        );
        assert_eq!(
            unpad(Zeroizing::new(vec![1; 1024])).unwrap_err(),
            CryptoError::Format
        );
    }

    #[test]
    fn a_context_is_length_prefixed() {
        assert_eq!(ctx(&[b"ab", b""]).unwrap(), [0, 2, b'a', b'b', 0, 0]);
        assert!(ctx(&[&vec![0; 65536]]).is_err());
    }
}
