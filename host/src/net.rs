//! The network gate (SPEC §5). Requests leave only for a declared endpoint, and only to a
//! destination host the user has consented to.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use base64::Engine;
use serde_json::{json, Map, Value};

use crate::state::App;

/// The destination a plugin endpoint currently points at, given the plugin's settings.
pub fn endpoint_url(app: &App, plugin: &str, endpoint: &str) -> Result<url::Url> {
    let ep = app.plugin(plugin)?.endpoint(endpoint).ok_or_else(|| anyhow!("{plugin} declares no endpoint {endpoint:?}"))?;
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
    Ok(json!({ "status": status, "headers": headers, "body_b64": base64::engine::general_purpose::STANDARD.encode(body) }))
}
