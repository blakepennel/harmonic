//! The network gate (SPEC §5). Requests leave only for a declared endpoint, and only to a
//! destination host the user has consented to.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use base64::Engine;
use serde_json::{Map, Value, json};

use crate::state::App;

/// The destination a plugin endpoint currently points at, given the plugin's settings.
pub fn endpoint_url(app: &App, plugin: &str, endpoint: &str) -> Result<url::Url> {
    let ep =
        app.plugin(plugin)?.endpoint(endpoint).ok_or_else(|| anyhow!("{plugin} declares no endpoint {endpoint:?}"))?;
    let raw = match (&ep.url, &ep.url_setting) {
        (Some(u), _) => u.clone(),
        (None, Some(key)) => app.settings(plugin)?.get(key).and_then(Value::as_str).unwrap_or_default().to_string(),
        (None, None) => bail!("endpoint {endpoint:?} has no url"),
    };
    let url = url::Url::parse(&raw).map_err(|e| anyhow!("invalid URL {raw:?}: {e}"))?;
    if !matches!(url.scheme(), "https" | "http") || url.host_str().is_none() {
        bail!("only http(s) URLs are allowed");
    }
    Ok(url)
}

pub async fn request(app: &Arc<App>, plugin: &str, p: Value) -> Result<Value> {
    let endpoint = p["endpoint"].as_str().ok_or_else(|| anyhow!("missing endpoint"))?;
    let allowed = endpoint_url(app, plugin, endpoint)?;
    let url = url::Url::parse(p["url"].as_str().unwrap_or_else(|| allowed.as_str()))?;
    let host = url.host_str().unwrap_or_default().to_string();
    // The request must go where the endpoint points, so a backend can't pick its own destination.
    if url.origin() != allowed.origin() {
        bail!("request to {host} doesn't match the configured endpoint ({})", allowed.host_str().unwrap_or_default());
    }
    if !app.is_enabled(plugin) || !app.has_consent(plugin, endpoint, &host) {
        // The runtime turns this into the consent dialog.
        bail!("consent_required: {plugin}/{endpoint} has no permission to contact {host}");
    }

    let method = reqwest::Method::from_bytes(p["method"].as_str().unwrap_or("POST").as_bytes())?;
    let mut req = reqwest::Client::builder()
        .timeout(Duration::from_secs(p["timeout"].as_u64().unwrap_or(120)))
        .build()?
        .request(method, url);
    if let Some(headers) = p["headers"].as_object() {
        for (k, v) in headers {
            req = req.header(k, v.as_str().unwrap_or_default());
        }
    }
    if let Some(body) = p["body_b64"].as_str() {
        req = req.body(base64::engine::general_purpose::STANDARD.decode(body)?);
    }
    log::info!("{plugin}/{endpoint}: request to {host}");
    let resp = req.send().await?;
    let status = resp.status().as_u16();
    let headers: Map<String, Value> = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), Value::String(v.to_str().unwrap_or_default().to_string())))
        .collect();
    let body = resp.bytes().await?;
    Ok(
        json!({ "status": status, "headers": headers, "body_b64": base64::engine::general_purpose::STANDARD.encode(body) }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{app, full_manifest, http_once, manifest};

    const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

    fn err(r: Result<impl std::fmt::Debug>) -> String {
        format!("{:#}", r.expect_err("expected an error"))
    }

    #[test]
    fn fixed_endpoint_urls() {
        let f = app(&[full_manifest("full")]);
        assert_eq!(endpoint_url(&f.app, "full", "fixed").unwrap().as_str(), "https://fixed.example.com/v1");
        assert!(err(endpoint_url(&f.app, "full", "nope")).contains("declares no endpoint"));
        assert!(err(endpoint_url(&f.app, "ghost", "api")).contains("unknown plugin"));
    }

    #[test]
    fn setting_driven_endpoint_urls() {
        let f = app(&[full_manifest("full")]);
        assert!(err(endpoint_url(&f.app, "full", "api")).contains("invalid URL"), "unset address");
        f.app.set_setting("full", "api_url", json!("https://api.example.com/v1")).unwrap();
        assert_eq!(endpoint_url(&f.app, "full", "api").unwrap().host_str(), Some("api.example.com"));
        for bad in ["file:///etc/passwd", "ftp://x.example/", "javascript:alert(1)", "data:text/plain,hi", "not a url"]
        {
            f.app.set_setting("full", "api_url", json!(bad)).unwrap();
            assert!(endpoint_url(&f.app, "full", "api").is_err(), "{bad}");
        }
    }

    #[test]
    fn endpoints_need_a_url_or_url_setting() {
        let m = manifest("bare", json!({ "permissions": { "network": { "endpoints": [{ "id": "x" }] } } }));
        let f = app(&[m]);
        assert!(err(endpoint_url(&f.app, "bare", "x")).contains("has no url"));
    }

    async fn configured(port: u16) -> crate::testing::Fixture {
        let f = app(&[full_manifest("full")]);
        f.app.set_setting("full", "api_url", json!(format!("http://127.0.0.1:{port}/v1"))).unwrap();
        f
    }

    #[tokio::test]
    async fn refuses_without_consent() {
        let f = configured(9).await;
        let e = err(request(&f.app, "full", json!({ "endpoint": "api", "url": "http://127.0.0.1:9/v1/x" })).await);
        assert!(e.starts_with("consent_required: full/api"), "{e}");
        assert!(e.contains("127.0.0.1"), "{e}");
    }

    #[tokio::test]
    async fn refuses_when_the_plugin_is_turned_off_even_with_consent() {
        let f = configured(9).await;
        f.app.grant("full", "api", "127.0.0.1").unwrap();
        f.app.config.lock().unwrap().enabled.insert("full".into(), false);
        let e = err(request(&f.app, "full", json!({ "endpoint": "api" })).await);
        assert!(e.starts_with("consent_required"), "{e}");
    }

    #[tokio::test]
    async fn a_backend_cannot_pick_its_own_destination() {
        let f = configured(9).await;
        f.app.grant("full", "api", "127.0.0.1").unwrap();
        for url in [
            "http://evil.example/v1",           // other host
            "http://127.0.0.1:10/v1",           // other port
            "https://127.0.0.1:9/v1",           // other scheme
            "http://127.0.0.1.evil.example:9/", // look-alike
        ] {
            let e = err(request(&f.app, "full", json!({ "endpoint": "api", "url": url })).await);
            assert!(e.contains("doesn't match the configured endpoint"), "{url}: {e}");
        }
        assert!(
            err(request(&f.app, "full", json!({ "endpoint": "undeclared" })).await).contains("declares no endpoint")
        );
        assert!(err(request(&f.app, "full", json!({})).await).contains("missing endpoint"));
    }

    #[tokio::test]
    async fn consent_for_another_host_does_not_carry_over() {
        let f = configured(9).await;
        f.app.grant("full", "api", "api.example.com").unwrap();
        assert!(err(request(&f.app, "full", json!({ "endpoint": "api" })).await).starts_with("consent_required"));
    }

    #[tokio::test]
    async fn forwards_method_headers_and_body_and_returns_the_response() {
        let (port, server) = http_once(201, &[("X-Reply", "yes")], b"{\"text\":\"hi\"}").await;
        let f = configured(port).await;
        f.app.grant("full", "api", "127.0.0.1").unwrap();
        let r = request(
            &f.app,
            "full",
            json!({
                "endpoint": "api",
                "url": format!("http://127.0.0.1:{port}/v1/audio/transcriptions"),
                "method": "PUT",
                "headers": { "Authorization": "Bearer sk-test", "Content-Type": "application/octet-stream" },
                "body_b64": B64.encode(b"\x00\x01audio"),
            }),
        )
        .await
        .unwrap();
        assert_eq!(r["status"], 201);
        assert_eq!(r["headers"]["x-reply"], "yes");
        assert_eq!(B64.decode(r["body_b64"].as_str().unwrap()).unwrap(), b"{\"text\":\"hi\"}");

        let raw = server.await.unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.starts_with("PUT /v1/audio/transcriptions HTTP/1.1"), "{text}");
        assert!(text.to_ascii_lowercase().contains("authorization: bearer sk-test"), "{text}");
        assert!(raw.ends_with(b"\x00\x01audio"), "body forwarded byte for byte");
    }

    #[tokio::test]
    async fn defaults_to_post_at_the_endpoint_url_and_passes_error_statuses_through() {
        let (port, server) = http_once(401, &[], b"{\"error\":{\"message\":\"bad key\"}}").await;
        let f = configured(port).await;
        f.app.grant("full", "api", "127.0.0.1").unwrap();
        let r = request(&f.app, "full", json!({ "endpoint": "api" })).await.unwrap();
        assert_eq!(r["status"], 401, "HTTP errors are the plugin's to interpret");
        let text = String::from_utf8_lossy(&server.await.unwrap()).to_string();
        assert!(text.starts_with("POST /v1 HTTP/1.1"), "{text}");
    }

    #[tokio::test]
    async fn rejects_bad_requests_before_sending() {
        let f = configured(9).await;
        f.app.grant("full", "api", "127.0.0.1").unwrap();
        assert!(request(&f.app, "full", json!({ "endpoint": "api", "method": "NOT A METHOD" })).await.is_err());
        assert!(request(&f.app, "full", json!({ "endpoint": "api", "body_b64": "%%%not base64" })).await.is_err());
    }
}
