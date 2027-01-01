//! Audited pure-Rust cryptography helpers consolidated onto `ring` + `argon2`:
//! - Argon2id password hashing & verification (salted via `ring::rand::SystemRandom`)
//! - HKDF-SHA256 + ChaCha20-Poly1305 AEAD encryption for database secrets at rest
//! - Constant-time SHA-256 verification for API keys and opaque session tokens

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce, UnboundKey},
    digest, hkdf, hmac,
    rand::{SecureRandom, SystemRandom},
};

use crate::error::{AppError, AppResult};

/// Fixed 32-byte HKDF key type for deriving per-record ChaCha20-Poly1305 subkeys.
struct SubkeyLen;
impl hkdf::KeyType for SubkeyLen {
    fn len(&self) -> usize {
        32
    }
}

#[derive(Clone)]
pub struct CryptoService {
    master_key: [u8; 32],
}

impl CryptoService {
    /// Derives a fixed 256-bit master key from `M9_ENCRYPTION_KEY` via SHA-256.
    pub fn from_secret(master_secret: &str) -> Self {
        let digest = digest::digest(&digest::SHA256, master_secret.as_bytes());
        let mut master_key = [0u8; 32];
        master_key.copy_from_slice(digest.as_ref());
        Self { master_key }
    }

    /// Derives a unique 256-bit ChaCha20-Poly1305 subkey for each record using HKDF-SHA256.
    fn derive_subkey(&self, salt_bytes: &[u8]) -> AppResult<LessSafeKey> {
        let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, salt_bytes);
        let prk = salt.extract(&self.master_key);
        let info: &[&[u8]] = &[b"m9sweeper-aead-v2"];
        let okm = prk
            .expand(info, SubkeyLen)
            .map_err(|_| AppError::Internal("hkdf expand failed".into()))?;
        let mut subkey = [0u8; 32];
        okm.fill(&mut subkey)
            .map_err(|_| AppError::Internal("hkdf fill failed".into()))?;
        let unbound = UnboundKey::new(&aead::CHACHA20_POLY1305, &subkey)
            .map_err(|_| AppError::Internal("aead key init failed".into()))?;
        Ok(LessSafeKey::new(unbound))
    }

    /// Encrypts plaintext into `v2:<b64_salt16>:<b64_nonce12>:<b64_ciphertext>` using
    /// per-record HKDF-SHA256 key derivation + ChaCha20-Poly1305 AEAD (224-bit random IV+salt).
    pub fn encrypt(&self, plaintext: &str) -> AppResult<String> {
        let rng = SystemRandom::new();
        let mut salt = [0u8; 16];
        let mut nonce_bytes = [0u8; 12];
        rng.fill(&mut salt)
            .map_err(|_| AppError::Internal("csprng salt generation failed".into()))?;
        rng.fill(&mut nonce_bytes)
            .map_err(|_| AppError::Internal("csprng nonce generation failed".into()))?;

        let key = self.derive_subkey(&salt)?;
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut in_out = plaintext.as_bytes().to_vec();
        key.seal_in_place_append_tag(nonce, Aad::from(b"m9sweeper-v2"), &mut in_out)
            .map_err(|_| AppError::Internal("encryption failed".into()))?;

        Ok(format!(
            "v2:{}:{}:{}",
            B64.encode(salt),
            B64.encode(nonce_bytes),
            B64.encode(in_out)
        ))
    }

    /// Decrypts `v2:<b64_salt16>:<b64_nonce12>:<b64_ciphertext>` back to plaintext.
    pub fn decrypt(&self, encoded: &str) -> AppResult<String> {
        let mut parts = encoded.split(':');
        let version = parts.next();
        let salt_b64 = parts.next();
        let nonce_b64 = parts.next();
        let ct_b64 = parts.next();
        if version != Some("v2")
            || salt_b64.is_none()
            || nonce_b64.is_none()
            || ct_b64.is_none()
            || parts.next().is_some()
        {
            return Err(AppError::Internal("invalid encrypted secret format".into()));
        }

        let salt = B64
            .decode(salt_b64.unwrap_or_default())
            .map_err(|_| AppError::Internal("invalid salt encoding".into()))?;
        let nonce_bytes = B64
            .decode(nonce_b64.unwrap_or_default())
            .map_err(|_| AppError::Internal("invalid nonce encoding".into()))?;
        let mut ct_bytes = B64
            .decode(ct_b64.unwrap_or_default())
            .map_err(|_| AppError::Internal("invalid ciphertext encoding".into()))?;

        if salt.len() != 16 {
            return Err(AppError::Internal("invalid salt length".into()));
        }
        let nonce_arr: [u8; 12] = nonce_bytes
            .try_into()
            .map_err(|_| AppError::Internal("invalid nonce length".into()))?;

        let key = self.derive_subkey(&salt)?;
        let nonce = Nonce::assume_unique_for_key(nonce_arr);
        let plaintext = key
            .open_in_place(nonce, Aad::from(b"m9sweeper-v2"), &mut ct_bytes)
            .map_err(|_| AppError::Internal("decryption failed".into()))?;

        String::from_utf8(plaintext.to_vec())
            .map_err(|_| AppError::Internal("decrypted payload is not valid utf-8".into()))
    }
}

/// Fills `buf` with cryptographically secure random bytes from the OS CSPRNG via `ring`.
pub fn fill_random(buf: &mut [u8]) -> AppResult<()> {
    SystemRandom::new()
        .fill(buf)
        .map_err(|_| AppError::Internal("OS CSPRNG failure".into()))
}

pub fn hash_password(password: &str) -> AppResult<String> {
    let mut salt_bytes = [0u8; 16];
    fill_random(&mut salt_bytes)?;
    let salt = SaltString::encode_b64(&salt_bytes)
        .map_err(|_| AppError::Internal("salt encoding failed".into()))?;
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

/// Computes raw 32-byte SHA-256 digest via `ring`.
pub fn sha256_bytes(input: &[u8]) -> [u8; 32] {
    let d = digest::digest(&digest::SHA256, input);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

pub fn sha256_hex(input: &str) -> String {
    m9_shared::to_hex(&sha256_bytes(input.as_bytes()))
}

pub fn constant_time_eq_hex(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let key = hmac::Key::new(hmac::HMAC_SHA256, b"m9sweeper-constant-time-eq");
    let tag = hmac::sign(&key, b.as_bytes());
    hmac::verify(&key, a.as_bytes(), tag.as_ref()).is_ok()
}

/// Generates a cryptographically random 256-bit opaque token (64 hex chars).
pub fn generate_opaque_token() -> String {
    let mut buf = [0u8; 32];
    // `SystemRandom` only fails if the OS RNG syscall itself is unavailable.
    let _ = fill_random(&mut buf);
    m9_shared::to_hex(&buf)
}

/// Generates an API key returning `(prefix, full_plaintext_key, sha256_hash)`.
pub fn generate_api_key() -> (String, String, String) {
    let mut prefix_bytes = [0u8; 4];
    let mut secret_bytes = [0u8; 24];
    let _ = fill_random(&mut prefix_bytes);
    let _ = fill_random(&mut secret_bytes);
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
        assert!(enc.starts_with("v2:"));
        assert_ne!(enc, "kubeconfig-yaml-secret");
        assert_eq!(svc.decrypt(&enc).unwrap(), "kubeconfig-yaml-secret");

        // Fresh encryption of the same plaintext must produce distinct ciphertexts (unique salt+nonce)
        let enc2 = svc.encrypt("kubeconfig-yaml-secret").unwrap();
        assert_ne!(enc, enc2);
        assert_eq!(svc.decrypt(&enc2).unwrap(), "kubeconfig-yaml-secret");

        // Wrong master key fails authentication
        let wrong_svc = CryptoService::from_secret("different-key");
        assert!(wrong_svc.decrypt(&enc).is_err());

        // Tampering with ciphertext fails Poly1305 tag verification
        let mut parts: Vec<String> = enc.split(':').map(String::from).collect();
        let mut ct = B64.decode(&parts[3]).unwrap();
        ct[0] ^= 0xff;
        parts[3] = B64.encode(ct);
        assert!(svc.decrypt(&parts.join(":")).is_err());

        // Tampering with salt alters HKDF subkey and fails verification
        let mut parts2: Vec<String> = enc.split(':').map(String::from).collect();
        let mut salt = B64.decode(&parts2[1]).unwrap();
        salt[0] ^= 0x01;
        parts2[1] = B64.encode(salt);
        assert!(svc.decrypt(&parts2.join(":")).is_err());
    }

    #[test]
    fn sha256_matches_nist_test_vector() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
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
