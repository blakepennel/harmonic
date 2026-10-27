//! Minimal Chrome DevTools Protocol client: we only need Runtime.* on one page.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

pub struct Cdp {
    out: mpsc::UnboundedSender<Message>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    next_id: AtomicU64,
}

/// Protocol events: (method, params). The channel closes when Signal goes away.
pub type Events = mpsc::UnboundedReceiver<(String, Value)>;

impl Cdp {
    pub async fn connect(ws_url: &str) -> Result<(Arc<Self>, Events)> {
        // No Origin header is sent, so Chromium accepts us without --remote-allow-origins.
        let (ws, _) = tokio_tungstenite::connect_async(ws_url).await?;
        let (mut sink, mut stream) = ws.split();
        let (out, mut out_rx) = mpsc::unbounded_channel::<Message>();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let cdp = Arc::new(Self { out, pending: Mutex::new(HashMap::new()), next_id: AtomicU64::new(1) });

        tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                if sink.send(msg).await.is_err() {
                    break;
                }
            }
        });
        let reader = cdp.clone();
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Message::Text(text) = msg else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                if let Some(id) = v.get("id").and_then(Value::as_u64) {
                    if let Some(tx) = reader.pending.lock().unwrap().remove(&id) {
                        let _ = tx.send(v);
                    }
                } else if let Some(method) = v.get("method").and_then(Value::as_str) {
                    let _ = ev_tx.send((method.to_string(), v.get("params").cloned().unwrap_or(Value::Null)));
                }
            }
            reader.pending.lock().unwrap().clear(); // wakes callers with an error
        });
        Ok((cdp, ev_rx))
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = json!({ "id": id, "method": method, "params": params }).to_string();
        self.out.send(Message::Text(msg.into())).map_err(|_| anyhow!("DevTools connection closed"))?;
        let reply = rx.await.map_err(|_| anyhow!("DevTools connection closed"))?;
        if let Some(err) = reply.get("error") {
            return Err(anyhow!("{method}: {err}"));
        }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Runs a script in one execution context, reporting script exceptions as errors.
    pub async fn evaluate(&self, context_id: i64, expression: &str) -> Result<Value> {
        let r = self
            .call("Runtime.evaluate", json!({ "expression": expression, "contextId": context_id, "returnByValue": true }))
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            return Err(anyhow!("script error: {}", ex.pointer("/exception/description").unwrap_or(ex)));
        }
        Ok(r.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }
}

/// The WebSocket URL of Signal's main window.
pub async fn page_ws_url(port: u16) -> Result<Option<String>> {
    let body = reqwest::get(format!("http://127.0.0.1:{port}/json")).await?.text().await?;
    let targets: Vec<Value> = serde_json::from_str(&body)?;
    Ok(targets
        .iter()
        .find(|t| t["type"] == "page" && t["url"].as_str().is_some_and(|u| u.ends_with("background.html")))
        .and_then(|t| t["webSocketDebuggerUrl"].as_str().map(String::from)))
}
