//! Audited pure-Rust cryptography helpers:
//! - Argon2id password hashing & verification
//! - XChaCha20-Poly1305 AEAD encryption for database secrets at rest
//! - Constant-time SHA-256 verification for API keys and opaque session tokens

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit},
};
use rand::RngCore;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::error::{AppError, AppResult};

#[derive(Clone)]
pub struct CryptoService {
    aead_key: [u8; 32],
}

impl CryptoService {
    /// Derives a fixed 256-bit AEAD key from `M9_ENCRYPTION_KEY` via SHA-256.
    pub fn from_secret(master_secret: &str) -> Self {
        let digest = Sha256::digest(master_secret.as_bytes());
        let mut aead_key = [0u8; 32];
        aead_key.copy_from_slice(&digest);
        Self { aead_key }
    }

    /// Encrypts plaintext into `v1:<b64_nonce>:<b64_ciphertext>` using XChaCha20-Poly1305.
    pub fn encrypt(&self, plaintext: &str) -> AppResult<String> {
        let cipher = XChaCha20Poly1305::new((&self.aead_key).into());
        let mut nonce_bytes = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = XNonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|_| AppError::Internal("encryption failed".into()))?;
        Ok(format!(
            "v1:{}:{}",
            B64.encode(nonce_bytes),
            B64.encode(ciphertext)
        ))
    }

    /// Decrypts `v1:<b64_nonce>:<b64_ciphertext>` back to plaintext.
    pub fn decrypt(&self, encoded: &str) -> AppResult<String> {
        let mut parts = encoded.split(':');
        let version = parts.next();
        let nonce_b64 = parts.next();
        let ct_b64 = parts.next();
        if version != Some("v1") || nonce_b64.is_none() || ct_b64.is_none() {
            return Err(AppError::Internal("invalid encrypted secret format".into()));
        }
        let nonce_bytes = B64
            .decode(nonce_b64.unwrap_or_default())
            .map_err(|_| AppError::Internal("invalid nonce encoding".into()))?;
        let ct_bytes = B64
            .decode(ct_b64.unwrap_or_default())
            .map_err(|_| AppError::Internal("invalid ciphertext encoding".into()))?;
        if nonce_bytes.len() != 24 {
            return Err(AppError::Internal("invalid nonce length".into()));
        }
        let cipher = XChaCha20Poly1305::new((&self.aead_key).into());
        let plaintext = cipher
            .decrypt(XNonce::from_slice(&nonce_bytes), ct_bytes.as_slice())
            .map_err(|_| AppError::Internal("decryption failed".into()))?;
        String::from_utf8(plaintext)
            .map_err(|_| AppError::Internal("decrypted payload is not valid utf-8".into()))
    }
}

pub fn hash_password(password: &str) -> AppResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|_| AppError::Internal("password hashing failed".into()))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn sha256_hex(input: &str) -> String {
    m9_shared::to_hex(&Sha256::digest(input.as_bytes()))
}

pub fn constant_time_eq_hex(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// Generates a cryptographically random 256-bit opaque token (64 hex chars).
pub fn generate_opaque_token() -> String {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    m9_shared::to_hex(&buf)
}

/// Generates an API key returning `(prefix, full_plaintext_key, sha256_hash)`.
pub fn generate_api_key() -> (String, String, String) {
    let mut prefix_bytes = [0u8; 4];
    let mut secret_bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut prefix_bytes);
    rand::thread_rng().fill_bytes(&mut secret_bytes);
    let prefix = format!("m9s_{}", m9_shared::to_hex(&prefix_bytes));
    let full = format!("{prefix}.{}", m9_shared::to_hex(&secret_bytes));
    let hash = sha256_hex(&full);
    (prefix, full, hash)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn aead_round_trip_and_tamper_rejection() {
        let svc = CryptoService::from_secret("super-secret-master-key");
        let enc = svc.encrypt("kubeconfig-yaml-secret").unwrap();
        assert_ne!(enc, "kubeconfig-yaml-secret");
        assert_eq!(svc.decrypt(&enc).unwrap(), "kubeconfig-yaml-secret");

        let wrong_svc = CryptoService::from_secret("different-key");
        assert!(wrong_svc.decrypt(&enc).is_err());
    }

    #[test]
    fn argon2_password_hash_and_verify() {
        let hash = hash_password("CorrectHorseBatteryStaple!").unwrap();
        assert!(verify_password("CorrectHorseBatteryStaple!", &hash));
        assert!(!verify_password("WrongPassword", &hash));
    }

    #[test]
    fn api_key_generation_and_constant_time_hash_check() {
        let (prefix, full, hash) = generate_api_key();
        assert!(prefix.starts_with("m9s_"));
        assert!(full.starts_with(&prefix));
        assert!(constant_time_eq_hex(&sha256_hex(&full), &hash));
        assert!(!constant_time_eq_hex(&sha256_hex("m9s_fake"), &hash));
    }
}
