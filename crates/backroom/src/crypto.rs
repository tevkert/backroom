//! The few primitives backroom derives its own values with: HMAC-SHA256 (page section versions,
//! list cursor keys) and one-shot AES-256-GCM sealing (list cursors).

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{AeadInOut, KeyInit, Nonce, Tag};

/// HMAC-SHA256 of `message` under `key`.
pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut block = [0_u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Encrypts `buffer` in place under `key` with `aad` authenticated beside it, and returns the tag.
/// The nonce is all zeros, so `key` must never seal a second message: callers derive a fresh key
/// for each one.
pub(crate) fn seal_once(key: &[u8; 32], aad: &[u8], buffer: &mut [u8]) -> [u8; 16] {
    let cipher = Aes256Gcm::new(key.into());
    let nonce = Nonce::<Aes256Gcm>::default();
    let tag = cipher
        .encrypt_inout_detached(&nonce, aad, buffer.into())
        .expect("GCM seals up to 64 GiB");
    tag.into()
}

/// Decrypts what [`seal_once`] sealed, in place; `false` (and `buffer` unusable) when the tag
/// doesn't authenticate `buffer` and `aad` under `key`.
pub(crate) fn open_once(key: &[u8; 32], aad: &[u8], buffer: &mut [u8], tag: &[u8; 16]) -> bool {
    let cipher = Aes256Gcm::new(key.into());
    let nonce = Nonce::<Aes256Gcm>::default();
    let tag = Tag::<Aes256Gcm>::from(*tag);
    cipher.decrypt_inout_detached(&nonce, aad, buffer.into(), &tag).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231 test case 2.
    #[test]
    fn hmac_matches_the_rfc() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_sealed_buffer_opens_only_with_its_key_and_data() {
        let key = [7_u8; 32];
        let mut buffer = *b"sixteen bytes!!!";
        let tag = seal_once(&key, b"bound", &mut buffer);
        assert_ne!(&buffer, b"sixteen bytes!!!");
        let mut opened = buffer;
        assert!(open_once(&key, b"bound", &mut opened, &tag));
        assert_eq!(&opened, b"sixteen bytes!!!");
        assert!(!open_once(&[8_u8; 32], b"bound", &mut buffer.clone(), &tag));
        assert!(!open_once(&key, b"other", &mut buffer.clone(), &tag));
        let mut flipped = buffer;
        flipped[0] ^= 1;
        assert!(!open_once(&key, b"bound", &mut flipped, &tag));
    }
}
