//! Shared pure-Rust domain types, OCI image reference parser, CVE/policy
//! compliance engine, native Kubesec manifest scorer, Trivy JSON parser,
//! pure-Rust AWS SigV4 signer, and 5-field cron matcher for m9sweeper v2.

pub mod auth;
pub mod compliance;
pub mod cron;
pub mod image_ref;
pub mod kubesec;
pub mod sbom;
pub mod sigv4;
pub mod trivy;
pub mod yaml;

pub const APP_NAME: &str = "m9sweeper";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Lowercase hex encoding helper (avoids an extra `hex` crate).
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}
