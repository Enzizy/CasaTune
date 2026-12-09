//! Secrets at rest (stream keys) and random tokens.

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::Aead,
};
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use rand::RngExt;
use sha2::{Digest, Sha256};

/// Encrypts with AES-256-GCM. Output: base64url(nonce || ciphertext).
pub fn encrypt(key: &[u8; 32], plaintext: &str) -> Result<String> {
    let cipher = Aes256Gcm::new(key.into());
    // 96-bit random nonce; fine for the low volume of keys we encrypt.
    let nonce_bytes: [u8; 12] = rand::rng().random();
    let nonce = Nonce::try_from(&nonce_bytes[..]).map_err(|_| anyhow!("bad nonce"))?;
    let ct = cipher
        .encrypt(&nonce, plaintext.as_bytes())
        .map_err(|_| anyhow!("encryption failed"))?;
    let mut out = nonce_bytes.to_vec();
    out.extend_from_slice(&ct);
    Ok(B64.encode(out))
}

pub fn decrypt(key: &[u8; 32], encoded: &str) -> Result<String> {
    let raw = B64.decode(encoded).context("bad ciphertext encoding")?;
    if raw.len() < 12 {
        return Err(anyhow!("ciphertext too short"));
    }
    let (nonce, ct) = raw.split_at(12);
    let cipher = Aes256Gcm::new(key.into());
    let nonce = Nonce::try_from(nonce).map_err(|_| anyhow!("bad nonce"))?;
    let pt = cipher
        .decrypt(&nonce, ct)
        .map_err(|_| anyhow!("decryption failed (wrong ENCRYPTION_KEY?)"))?;
    String::from_utf8(pt).context("plaintext not utf-8")
}

/// 32 random bytes, base64url. Used for session tokens and one-time codes.
pub fn random_token() -> String {
    let bytes: [u8; 32] = rand::rng().random();
    B64.encode(bytes)
}

/// Stored form of a token: hex SHA-256.
pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let key = [7u8; 32];
        let enc = encrypt(&key, "live_abcd-1234").unwrap();
        assert_ne!(enc, "live_abcd-1234");
        assert_eq!(decrypt(&key, &enc).unwrap(), "live_abcd-1234");
    }

    #[test]
    fn wrong_key_fails() {
        let enc = encrypt(&[1u8; 32], "secret").unwrap();
        assert!(decrypt(&[2u8; 32], &enc).is_err());
    }

    #[test]
    fn tokens_are_unique_and_hash_stable() {
        let a = random_token();
        let b = random_token();
        assert_ne!(a, b);
        assert_eq!(hash_token(&a), hash_token(&a));
        assert_eq!(hash_token(&a).len(), 64);
    }
}
