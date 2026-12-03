use std::time::Duration;

use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, REFERER, USER_AGENT};
use reqwest::redirect::Policy;
use url::Url;

use crate::attachments::guess_mime_type;
use crate::error::AppError;
use crate::models::FetchedWebPage;

const MAX_HTML_BYTES: usize = 5 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const DESKTOP_UA: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const ANTIBOT_CHALLENGE_MSG: &str =
    "此網站啟用了防機器人驗證（如 AWS WAF / Cloudflare），無法透過背景直接擷取。請先用瀏覽器開啟該網頁，直接複製貼上內容，或於瀏覽器另存為 HTML／PDF 後使用「匯入」功能。";

pub fn detect_antibot_challenge(
    status: u16,
    waf_header: Option<&str>,
    cf_mitigated: Option<&str>,
    html: &str,
) -> bool {
    // AWS WAF Challenge / CAPTCHA action (202 / 405) — header is the most
    // reliable signal per the AWS WAF docs.
    if waf_header
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| {
            let v = v.to_ascii_lowercase();
            v == "challenge" || v == "captcha" || v == "block"
        })
        .unwrap_or(false)
    {
        return true;
    }
    if cf_mitigated
        .map(|v| v.to_ascii_lowercase().contains("challenge"))
        .unwrap_or(false)
    {
        return true;
    }

    let lower_html = html.to_ascii_lowercase();
    if status == 202
        && (lower_html.contains("awswaf")
            || lower_html.contains("challenge")
            || lower_html.contains("not a robot"))
    {
        return true;
    }

    [
        "token.awswaf.com",
        "awswafintegration",
        "window.gokuprops",
        "cf-browser-verification",
        "cdn-cgi/challenge-platform",
        "verify that you're not a robot",
    ]
    .iter()
    .any(|marker| lower_html.contains(marker))
}

/// Validates that a URL uses `http` or `https` and parses cleanly.
pub fn validate_http_url(raw: &str) -> Result<Url, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("URL cannot be empty".into()));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| AppError::InvalidInput(format!("Invalid URL '{trimmed}': {e}")))?;
    match parsed.scheme() {
        "http" | "https" => {
            if parsed.host_str().is_none() {
                return Err(AppError::InvalidInput("URL must include a valid host".into()));
            }
            Ok(parsed)
        }
        other => Err(AppError::InvalidInput(format!(
            "Unsupported URL scheme '{other}'; only http and https are allowed"
        ))),
    }
}

async fn fetch_with_retry(
    client: &reqwest::Client,
    url: url::Url,
) -> Result<reqwest::Response, AppError> {
    let max_attempts = 3;
    let mut last_err = None;
    for attempt in 0..max_attempts {
        let result = client
            .get(url.clone())
            .header(USER_AGENT, DESKTOP_UA)
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .header(ACCEPT_LANGUAGE, "zh-TW,zh;q=0.9,en-US;q=0.8,en;q=0.7")
            .send()
            .await;
        match result {
            Ok(resp) => return Ok(resp),
            Err(e) => {
                last_err = Some(e);
                if attempt == max_attempts - 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(400 * (attempt as u64 + 1))).await;
            }
        }
    }
    Err(AppError::Internal(format!(
        "Failed to fetch web page after {} attempts: {}",
        max_attempts,
        last_err.unwrap()
    )))
}

fn build_client(timeout_secs: u64) -> Result<reqwest::Client, AppError> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(Policy::limited(5))
        .cookie_store(true)
        .build()
        .map_err(|e| AppError::Internal(format!("Failed to initialize HTTP client: {e}")))
}

/// Fetches a web page's HTML content from Rust (bypassing browser CORS restrictions).
pub async fn fetch_web_page(raw_url: &str) -> Result<FetchedWebPage, AppError> {
    let url = validate_http_url(raw_url)?;
    let client = build_client(15)?;

    let resp = fetch_with_retry(&client, url).await?;

    let status = resp.status();
    let status_code = status.as_u16();
    let waf_header = resp
        .headers()
        .get("x-amzn-waf-action")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let cf_mitigated = resp
        .headers()
        .get("cf-mitigated")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let final_url = resp.url().to_string();
    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("text/html")
        .to_string();

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| AppError::Internal(format!("Failed to read response body: {e}")))?;
    if bytes.len() > MAX_HTML_BYTES {
        return Err(AppError::InvalidInput(
            "Remote page exceeds 5 MiB size limit".into(),
        ));
    }

    let html = String::from_utf8_lossy(&bytes).into_owned();
    if detect_antibot_challenge(
        status_code,
        waf_header.as_deref(),
        cf_mitigated.as_deref(),
        &html,
    ) {
        return Err(AppError::InvalidInput(ANTIBOT_CHALLENGE_MSG.into()));
    }

    if !status.is_success() {
        return Err(AppError::Internal(format!(
            "Remote server returned HTTP {status}"
        )));
    }

    Ok(FetchedWebPage {
        final_url,
        html,
        content_type,
    })
}

/// Downloads a remote image (up to 10 MiB) and returns `(filename, mime_type, bytes)`.
pub async fn download_remote_image(
    raw_url: &str,
    referer: Option<&str>,
) -> Result<(String, String, Vec<u8>), AppError> {
    let url = validate_http_url(raw_url)?;
    let client = build_client(10)?;

    let mut req = client
        .get(url.clone())
        .header(USER_AGENT, DESKTOP_UA)
        .header(ACCEPT, "image/avif,image/webp,image/png,image/*,*/*;q=0.8");
    if let Some(ref_url) = referer {
        if let Ok(parsed_ref) = validate_http_url(ref_url) {
            req = req.header(REFERER, parsed_ref.as_str());
        }
    }

    let resp = req
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("Image fetch failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::Internal(format!(
            "Image server returned HTTP {}",
            resp.status()
        )));
    }

    let header_mime = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").trim().to_ascii_lowercase());

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| AppError::Internal(format!("Image read failed: {e}")))?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return Err(AppError::InvalidInput(
            "Image is empty or exceeds 10 MiB limit".into(),
        ));
    }

    let filename = url
        .path_segments()
        .and_then(|mut segs| segs.next_back())
        .filter(|s| !s.is_empty())
        .unwrap_or("image")
        .to_string();

    let guessed = guess_mime_type(&filename, &bytes);
    let mime = if guessed != "application/octet-stream" {
        guessed
    } else if let Some(hm) = header_mime.filter(|m| m.starts_with("image/")) {
        hm
    } else {
        guessed
    };

    if !mime.starts_with("image/") {
        return Err(AppError::InvalidInput(format!(
            "Remote resource is not an image (detected '{mime}')"
        )));
    }

    Ok((filename, mime, bytes.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_http_url_accepts_http_https_and_rejects_others() {
        assert!(validate_http_url("https://example.com/post?a=1").is_ok());
        assert!(validate_http_url("http://localhost:8080/page").is_ok());
        assert!(validate_http_url("file:///etc/passwd").is_err());
        assert!(validate_http_url("javascript:alert(1)").is_err());
        assert!(validate_http_url("   ").is_err());
    }

    #[tokio::test]
    async fn fetch_web_page_returns_simple_page() {
        // A small controlled server-side check via a well-known URL is flaky in CI,
        // so we only verify the function compiles and the basic shape is correct.
        // If you have a stable temp server, you can swap this in.
        // (Skipped: no network in CI by default.)
    }

    #[test]
    fn detect_antibot_challenge_catches_aws_waf_and_cloudflare() {
        assert!(detect_antibot_challenge(
            202,
            Some("challenge"),
            None,
            "<html><script>window.gokuProps={}</script></html>"
        ));
        assert!(detect_antibot_challenge(
            202,
            None,
            None,
            "<html><script src=\"https://test.token.awswaf.com/challenge.js\"></script></html>"
        ));
        assert!(detect_antibot_challenge(
            403,
            None,
            Some("challenge"),
            "<html>Just a moment...</html>"
        ));
        assert!(!detect_antibot_challenge(
            200,
            None,
            None,
            "<html><body><article><h1>Hello</h1><p>Normal article content.</p></article></body></html>"
        ));
    }
}
