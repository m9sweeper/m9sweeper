use axum::{
    http::{HeaderValue, header},
    response::IntoResponse,
};

/// RFC 4180 CSV field escaping with spreadsheet formula-injection neutralization.
pub fn escape_csv_field(raw: &str) -> String {
    let trimmed = raw.trim_start();
    let safe = if trimmed.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{raw}")
    } else {
        raw.to_string()
    };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

pub fn csv_download_response(filename: &str, body: String) -> impl IntoResponse {
    let disposition = format!("attachment; filename=\"{filename}\"");
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    if let Ok(hv) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, hv);
    }
    (headers, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutralizes_formula_injection_and_escapes_quotes() {
        assert_eq!(escape_csv_field("=cmd|'/C calc'!A0"), "'=cmd|'/C calc'!A0");
        assert_eq!(
            escape_csv_field("hello, \"world\""),
            "\"hello, \"\"world\"\"\""
        );
        assert_eq!(escape_csv_field("plain"), "plain");
    }
}
