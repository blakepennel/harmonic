//! Minimal Chrome DevTools Protocol client: we only need Runtime.* on one page.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

pub struct Cdp {
    out: mpsc::UnboundedSender<Message>,
    /// Calls awaiting a reply. `None` once the connection is gone, so a late call fails at once
    /// instead of waiting for a reply that can't come.
    pending: Mutex<Option<HashMap<u64, oneshot::Sender<Value>>>>,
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
        let cdp = Arc::new(Self { out, pending: Mutex::new(Some(HashMap::new())), next_id: AtomicU64::new(1) });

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
                    let tx = reader.pending.lock().unwrap().as_mut().and_then(|p| p.remove(&id));
                    if let Some(tx) = tx {
                        let _ = tx.send(v);
                    }
                } else if let Some(method) = v.get("method").and_then(Value::as_str) {
                    let _ = ev_tx.send((method.to_string(), v.get("params").cloned().unwrap_or(Value::Null)));
                }
            }
            // Wakes waiting callers with an error, and refuses new calls.
            reader.pending.lock().unwrap().take();
        });
        Ok((cdp, ev_rx))
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().as_mut().ok_or_else(|| anyhow!("DevTools connection closed"))?.insert(id, tx);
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
            .call(
                "Runtime.evaluate",
                json!({ "expression": expression, "contextId": context_id, "returnByValue": true }),
            )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::http_once;
    use tokio::net::TcpListener;
    use tokio_tungstenite::WebSocketStream;

    type Server = WebSocketStream<tokio::net::TcpStream>;

    /// A DevTools stand-in: `script` drives the server side of one connection.
    async fn devtools<F, Fut>(script: F) -> String
    where
        F: FnOnce(Server) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/devtools/page/1", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            script(tokio_tungstenite::accept_async(sock).await.unwrap()).await;
        });
        url
    }

    async fn recv_json(ws: &mut Server) -> Value {
        loop {
            match ws.next().await.unwrap().unwrap() {
                Message::Text(t) => return serde_json::from_str(&t).unwrap(),
                _ => continue,
            }
        }
    }

    async fn send_json(ws: &mut Server, v: Value) {
        ws.send(Message::Text(v.to_string().into())).await.unwrap();
    }

    #[tokio::test]
    async fn replies_are_matched_to_their_calls_in_any_order() {
        let url = devtools(|mut ws| async move {
            let a = recv_json(&mut ws).await;
            let b = recv_json(&mut ws).await;
            // Answer the second call first.
            send_json(&mut ws, json!({ "id": b["id"], "result": { "for": b["method"] } })).await;
            send_json(&mut ws, json!({ "id": a["id"], "result": { "for": a["method"], "params": a["params"] } })).await;
            let _ = ws.next().await;
        })
        .await;
        let (cdp, _events) = Cdp::connect(&url).await.unwrap();
        let (a, b) = tokio::join!(cdp.call("First.method", json!({ "x": 1 })), cdp.call("Second.method", json!({})));
        assert_eq!(a.unwrap(), json!({ "for": "First.method", "params": { "x": 1 } }));
        assert_eq!(b.unwrap(), json!({ "for": "Second.method" }));
    }

    #[tokio::test]
    async fn protocol_errors_become_errors() {
        let url = devtools(|mut ws| async move {
            let m = recv_json(&mut ws).await;
            send_json(
                &mut ws,
                json!({ "id": m["id"], "error": { "code": -32601, "message": "'Nope.x' wasn't found" } }),
            )
            .await;
            let _ = ws.next().await;
        })
        .await;
        let (cdp, _events) = Cdp::connect(&url).await.unwrap();
        let e = cdp.call("Nope.x", json!({})).await.unwrap_err().to_string();
        assert!(e.starts_with("Nope.x:") && e.contains("wasn't found"), "{e}");
    }

    #[tokio::test]
    async fn evaluate_targets_a_context_and_reports_script_exceptions() {
        let url = devtools(|mut ws| async move {
            let m = recv_json(&mut ws).await;
            assert_eq!(m["method"], "Runtime.evaluate");
            assert_eq!(m["params"]["contextId"], 7);
            assert_eq!(m["params"]["returnByValue"], true);
            send_json(&mut ws, json!({ "id": m["id"], "result": { "result": { "type": "number", "value": 42 } } }))
                .await;
            let m = recv_json(&mut ws).await;
            let ex = json!({ "exceptionId": 1, "exception": { "description": "ReferenceError: nope is not defined" } });
            send_json(&mut ws, json!({ "id": m["id"], "result": { "result": {}, "exceptionDetails": ex } })).await;
            let m = recv_json(&mut ws).await;
            send_json(&mut ws, json!({ "id": m["id"], "result": { "result": { "type": "undefined" } } })).await;
            let _ = ws.next().await;
        })
        .await;
        let (cdp, _events) = Cdp::connect(&url).await.unwrap();
        assert_eq!(cdp.evaluate(7, "6 * 7").await.unwrap(), 42);
        let e = cdp.evaluate(7, "nope").await.unwrap_err().to_string();
        assert!(e.contains("script error") && e.contains("ReferenceError"), "{e}");
        assert_eq!(cdp.evaluate(7, "undefined").await.unwrap(), Value::Null);
    }

    #[tokio::test]
    async fn events_arrive_on_the_channel_until_disconnect() {
        let url = devtools(|mut ws| async move {
            send_json(
                &mut ws,
                json!({ "method": "Runtime.executionContextCreated", "params": { "context": { "id": 3 } } }),
            )
            .await;
            ws.send(Message::Text("not json".into())).await.unwrap();
            send_json(&mut ws, json!({ "id": 999, "result": {} })).await; // a reply nobody waits for
            send_json(&mut ws, json!({ "method": "Runtime.bindingCalled", "params": { "payload": "{}" } })).await;
            ws.close(None).await.unwrap();
        })
        .await;
        let (_cdp, mut events) = Cdp::connect(&url).await.unwrap();
        let (m, p) = events.recv().await.unwrap();
        assert_eq!((m.as_str(), &p["context"]["id"]), ("Runtime.executionContextCreated", &json!(3)));
        assert_eq!(events.recv().await.unwrap().0, "Runtime.bindingCalled", "junk and stray replies are skipped");
        assert!(events.recv().await.is_none(), "the channel closes when Signal goes away");
    }

    #[tokio::test]
    async fn pending_calls_fail_when_the_connection_drops() {
        let url = devtools(|mut ws| async move {
            let _ = recv_json(&mut ws).await;
            ws.close(None).await.unwrap();
        })
        .await;
        let (cdp, _events) = Cdp::connect(&url).await.unwrap();
        let e = cdp.call("Runtime.enable", json!({})).await.unwrap_err().to_string();
        assert!(e.contains("connection closed"), "{e}");
        assert!(cdp.call("Runtime.enable", json!({})).await.is_err(), "later calls fail too");
    }

    #[tokio::test]
    async fn finds_signals_main_window() {
        let targets = json!([
            { "type": "service_worker", "url": "file:///x/background.html", "webSocketDebuggerUrl": "ws://wrong-type" },
            { "type": "page", "url": "file:///x/settings.html", "webSocketDebuggerUrl": "ws://wrong-page" },
            { "type": "page", "url": "file:///C:/Signal/resources/app.asar/background.html", "webSocketDebuggerUrl": "ws://main" }
        ]);
        let body: &'static [u8] = Box::leak(targets.to_string().into_bytes().into_boxed_slice());
        let (port, _server) = http_once(200, &[], body).await;
        assert_eq!(page_ws_url(port).await.unwrap().as_deref(), Some("ws://main"));

        let (port, _server) = http_once(200, &[], b"[]").await;
        assert_eq!(page_ws_url(port).await.unwrap(), None, "Signal is still starting");
    }
}
