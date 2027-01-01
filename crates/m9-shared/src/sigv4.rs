//! Minimal pure-Rust AWS Signature Version 4 signer for ECR & S3 over `reqwest` + `ring`.
//! Eliminates monolithic `aws-sdk-*` crate bundles and duplicate `sha2`/`hmac` crates completely.

use chrono::{DateTime, Utc};
use ring::{digest, hmac};

use crate::to_hex;

pub struct SigV4Input<'a> {
    pub method: &'a str,
    pub host: &'a str,
    pub canonical_uri: &'a str,
    pub canonical_query: &'a str,
    pub region: &'a str,
    pub service: &'a str,
    pub access_key: &'a str,
    pub secret_key: &'a str,
    pub payload: &'a [u8],
    pub extra_headers: &'a [(&'a str, &'a str)],
    pub timestamp: DateTime<Utc>,
}

pub struct SigV4Headers {
    pub x_amz_date: String,
    pub x_amz_content_sha256: String,
    pub authorization: String,
}

fn sha256_hex(data: &[u8]) -> String {
    to_hex(digest::digest(&digest::SHA256, data).as_ref())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&k, data).as_ref().to_vec()
}

/// Computes AWS SigV4 `Authorization`, `x-amz-date`, and `x-amz-content-sha256` headers.
pub fn sign_request(input: &SigV4Input<'_>) -> SigV4Headers {
    let amz_date = input.timestamp.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = input.timestamp.format("%Y%m%d").to_string();
    let payload_hash = sha256_hex(input.payload);

    let mut headers: Vec<(String, String)> = vec![
        ("host".to_string(), input.host.trim().to_string()),
        ("x-amz-content-sha256".to_string(), payload_hash.clone()),
        ("x-amz-date".to_string(), amz_date.clone()),
    ];
    for (k, v) in input.extra_headers {
        headers.push((k.to_ascii_lowercase(), v.trim().to_string()));
    }
    headers.sort_by(|a, b| a.0.cmp(&b.0));

    let canonical_headers: String = headers.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed_headers: String = headers
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        input.method,
        input.canonical_uri,
        input.canonical_query,
        canonical_headers,
        signed_headers,
        payload_hash
    );

    let credential_scope = format!(
        "{}/{}/{}/aws4_request",
        date_stamp, input.region, input.service
    );
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{}\n{}",
        amz_date,
        credential_scope,
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(
        format!("AWS4{}", input.secret_key).as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, input.region.as_bytes());
    let k_service = hmac_sha256(&k_region, input.service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = to_hex(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        input.access_key, credential_scope, signed_headers, signature
    );

    SigV4Headers {
        x_amz_date: amz_date,
        x_amz_content_sha256: payload_hash,
        authorization,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn signs_ecr_request_deterministically() {
        let ts = Utc.with_ymd_and_hms(2026, 12, 31, 0, 0, 0).unwrap();
        let headers = sign_request(&SigV4Input {
            method: "POST",
            host: "api.ecr.us-east-1.amazonaws.com",
            canonical_uri: "/",
            canonical_query: "",
            region: "us-east-1",
            service: "ecr",
            access_key: "AKIAIOSFODNN7EXAMPLE",
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            payload: b"{}",
            extra_headers: &[(
                "x-amz-target",
                "AmazonEC2ContainerRegistry_V20150921.GetAuthorizationToken",
            )],
            timestamp: ts,
        });

        assert_eq!(headers.x_amz_date, "20261231T000000Z");
        assert_eq!(
            headers.x_amz_content_sha256,
            "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
        );
        assert!(headers.authorization.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20261231/us-east-1/ecr/aws4_request,"
        ));
        assert!(
            headers
                .authorization
                .contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-target")
        );
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231_vector_1() {
        // RFC 4231 Test Case 1: key = 20 bytes of 0x0b, data = "Hi There"
        let sig = to_hex(&hmac_sha256(&[0x0bu8; 20], b"Hi There"));
        assert_eq!(
            sig,
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }
}
