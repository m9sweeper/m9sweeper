//! Pure-Rust AWS ECR authorization token exchange using `m9_shared::sigv4` (zero AWS SDK).

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use m9_shared::sigv4::{SigV4Input, sign_request};
use serde_json::Value;

/// Exchanges AWS IAM credentials for a short-lived ECR registry password via SigV4-signed HTTPS.
#[allow(dead_code)]
pub async fn fetch_ecr_password(
    http: &reqwest::Client,
    region: &str,
    access_key: &str,
    secret_key: &str,
) -> Result<String, String> {
    let host = format!("api.ecr.{region}.amazonaws.com");
    let body = b"{}";
    let sig = sign_request(&SigV4Input {
        method: "POST",
        host: &host,
        canonical_uri: "/",
        canonical_query: "",
        region,
        service: "ecr",
        access_key,
        secret_key,
        payload: body,
        extra_headers: &[
            ("content-type", "application/x-amz-json-1.1"),
            (
                "x-amz-target",
                "AmazonEC2ContainerRegistry_V20150921.GetAuthorizationToken",
            ),
        ],
        timestamp: chrono::Utc::now(),
    });

    let resp = http
        .post(format!("https://{host}/"))
        .header("content-type", "application/x-amz-json-1.1")
        .header(
            "x-amz-target",
            "AmazonEC2ContainerRegistry_V20150921.GetAuthorizationToken",
        )
        .header("x-amz-date", sig.x_amz_date)
        .header("x-amz-content-sha256", sig.x_amz_content_sha256)
        .header("authorization", sig.authorization)
        .body(body.as_slice())
        .send()
        .await
        .map_err(|e| format!("ECR request failed: {e}"))?;

    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("ECR JSON decode failed: {e}"))?;
    let b64_token = v
        .pointer("/authorizationData/0/authorizationToken")
        .and_then(Value::as_str)
        .ok_or("ECR response missing authorizationToken")?;
    let decoded = B64
        .decode(b64_token)
        .map_err(|_| "invalid base64 ECR token")?;
    let text = String::from_utf8(decoded).map_err(|_| "non-utf8 ECR token")?;
    Ok(text.strip_prefix("AWS:").unwrap_or(&text).to_string())
}
