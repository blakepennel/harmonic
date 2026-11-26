//! Attaches to Signal, injects the runtime and plugin UIs, and serves the runtime's requests.

use std::sync::Arc;

use anyhow::{Result, anyhow};
use serde_json::{Value, json};

use crate::cdp::Cdp;
use crate::state::App;
use crate::{backend, net};

const ISOLATED_WORLD: &str = "Electron Isolated Context";
const BINDING: &str = "__harmonicHost";
const RUNTIME_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../runtime/dist/harmonic.js"));

/// Runs until Signal closes or the connection drops.
pub async fn run(app: Arc<App>, port: u16) -> Result<()> {
    let ws = crate::cdp::page_ws_url(port).await?.ok_or_else(|| anyhow!("Signal window not found"))?;
    let (cdp, mut events) = Cdp::connect(&ws).await?;
    *app.cdp.lock().unwrap() = Some(cdp.clone());
    log::info!("attached to Signal on port {port}");

    cdp.call("Runtime.addBinding", json!({ "name": BINDING, "executionContextName": ISOLATED_WORLD })).await?;
    cdp.call("Runtime.enable", json!({})).await?; // replays executionContextCreated for live contexts

    while let Some((method, params)) = events.recv().await {
        match method.as_str() {
            "Runtime.executionContextCreated" => {
                let ctx = &params["context"];
                if ctx["name"] == ISOLATED_WORLD && ctx["auxData"]["type"] == "isolated" {
                    let id = ctx["id"].as_i64().unwrap_or_default();
                    app.contexts.lock().unwrap().insert(id);
                    tokio::spawn(inject(app.clone(), cdp.clone(), id));
                }
            }
            "Runtime.executionContextDestroyed" => {
                if let Some(id) = params["executionContextId"].as_i64() {
                    app.contexts.lock().unwrap().remove(&id);
                }
            }
            "Runtime.executionContextsCleared" => app.contexts.lock().unwrap().clear(),
            "Runtime.bindingCalled" if params["name"] == BINDING => {
                let ctx = params["executionContextId"].as_i64().unwrap_or_default();
                let payload = params["payload"].as_str().unwrap_or("{}").to_string();
                tokio::spawn(serve(app.clone(), cdp.clone(), ctx, payload));
            }
            _ => {}
        }
    }

    *app.cdp.lock().unwrap() = None;
    app.contexts.lock().unwrap().clear();
    backend::stop_all(&app).await;
    Ok(())
}

async fn inject(app: Arc<App>, cdp: Arc<Cdp>, ctx: i64) {
    if let Err(e) = cdp.evaluate(ctx, RUNTIME_JS).await {
        log::error!("runtime injection failed: {e:#}");
        return;
    }
    log::info!("runtime injected into context {ctx}");
    for plugin in &app.plugins {
        if app.is_enabled(&plugin.manifest.id) {
            inject_plugin(&cdp, ctx, plugin).await;
        }
    }
}

async fn inject_plugin(cdp: &Cdp, ctx: i64, plugin: &crate::manifest::Plugin) {
    let Some(ui) = &plugin.manifest.ui else { return };
    let id = &plugin.manifest.id;
    match std::fs::read_to_string(plugin.dir.join(&ui.script)) {
        Ok(src) => match cdp.evaluate(ctx, &src).await {
            Ok(_) => log::info!("loaded {id} UI"),
            Err(e) => log::error!("{id} UI failed: {e:#}"),
        },
        Err(e) => log::error!("{id}: can't read {}: {e}", ui.script),
    }
}

/// Sends a backend event to every live Signal window.
pub async fn emit(app: &App, plugin: &str, name: &str, data: Value) {
    let expr = format!("window.__harmonic&&window.__harmonic._event({},{},{})", json!(plugin), json!(name), data);
    broadcast(app, &expr).await;
}

async fn broadcast(app: &App, expr: &str) {
    let cdp = app.cdp.lock().unwrap().clone();
    let contexts: Vec<i64> = app.contexts.lock().unwrap().iter().copied().collect();
    if let Some(cdp) = cdp {
        for ctx in contexts {
            let _ = cdp.evaluate(ctx, expr).await;
        }
    }
}

async fn serve(app: Arc<App>, cdp: Arc<Cdp>, ctx: i64, payload: String) {
    let req: Value = serde_json::from_str(&payload).unwrap_or_default();
    let (ok, data) = match dispatch(&app, &req).await {
        Ok(v) => (true, v),
        Err(e) => {
            log::warn!("{} failed: {e:#}", req["op"]);
            (false, Value::String(format!("{e:#}")))
        }
    };
    let expr = format!("window.__harmonic&&window.__harmonic._reply({},{},{})", req["id"], ok, data);
    if let Err(e) = cdp.evaluate(ctx, &expr).await {
        log::warn!("reply failed: {e:#}");
    }
}

fn plugin_info(app: &App, p: &crate::manifest::Plugin) -> Value {
    let id = &p.manifest.id;
    let endpoints: serde_json::Map<String, Value> = p
        .manifest
        .permissions
        .network
        .iter()
        .flat_map(|n| &n.endpoints)
        .map(|e| {
            let host = net::endpoint_url(app, id, &e.id).ok().and_then(|u| u.host_str().map(String::from));
            (e.id.clone(), json!({ "host": host }))
        })
        .collect();
    json!({
        "id": id,
        "manifest": p.raw,
        "enabled": app.is_enabled(id),
        "settings": app.settings(id).unwrap_or_default(),
        "secrets_set": app.secrets_set(id),
        "consents": app.consents_for(id),
        "endpoints": endpoints,
    })
}

async fn dispatch(app: &Arc<App>, req: &Value) -> Result<Value> {
    let op = req["op"].as_str().unwrap_or_default();
    let plugin = req["plugin"].as_str().unwrap_or_default();
    let s = |k: &str| req[k].as_str().ok_or_else(|| anyhow!("missing {k}"));
    let require_enabled = || {
        if app.is_enabled(plugin) { Ok(()) } else { Err(anyhow!("{plugin} is turned off")) }
    };

    match op {
        "hello" => Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "platform": crate::PLATFORM,
            "host": { "relaunch_after_update": app.config.lock().unwrap().relaunch_after_update },
            "plugins": app.plugins.iter().map(|p| plugin_info(app, p)).collect::<Vec<_>>(),
        })),
        "plugin.info" => Ok(plugin_info(app, app.plugin(plugin)?)),
        "plugin.enable" => {
            let enabled = req["enabled"].as_bool().unwrap_or(true);
            let p = app.plugin(plugin)?;
            app.config.lock().unwrap().enabled.insert(plugin.into(), enabled);
            app.save_config()?;
            if enabled {
                let cdp = app.cdp.lock().unwrap().clone();
                let contexts: Vec<i64> = app.contexts.lock().unwrap().iter().copied().collect();
                if let Some(cdp) = cdp {
                    for ctx in contexts {
                        inject_plugin(&cdp, ctx, p).await;
                    }
                }
            } else {
                broadcast(app, &format!("window.__harmonic&&window.__harmonic._unload({})", json!(plugin))).await;
                backend::stop(app, plugin).await;
            }
            Ok(plugin_info(app, p))
        }
        "settings.set" => {
            let settings = app.set_setting(plugin, s("key")?, req["value"].clone())?;
            let running = app.backends.lock().await.get(plugin).cloned();
            if let Some(b) = running {
                let _ = b.notify("settings.changed", json!({ "settings": settings })).await;
            }
            Ok(plugin_info(app, app.plugin(plugin)?))
        }
        "secrets.set" => {
            app.secret_set(plugin, s("key")?, req["value"].as_str().map(String::from))?;
            Ok(plugin_info(app, app.plugin(plugin)?))
        }
        "store.get" => app.store_get(plugin, s("key")?),
        "store.set" => app.store_set(plugin, s("key")?, req["value"].clone()).map(|_| Value::Null),
        "store.clear" => app.store_clear(plugin).map(|_| Value::Null),
        "backend.call" => {
            require_enabled()?;
            let b = backend::get(app, plugin).await?;
            b.call(s("method")?, req["params"].clone()).await
        }
        "consent.grant" => {
            app.grant(plugin, s("endpoint")?, s("host")?)?;
            Ok(plugin_info(app, app.plugin(plugin)?))
        }
        "consent.revoke" => {
            app.revoke(plugin, s("endpoint")?, s("host")?)?;
            Ok(plugin_info(app, app.plugin(plugin)?))
        }
        "host.set" => {
            if s("key")? != "relaunch_after_update" {
                return Err(anyhow!("unknown host setting"));
            }
            app.config.lock().unwrap().relaunch_after_update = req["value"].as_bool().unwrap_or(true);
            app.save_config()?;
            Ok(Value::Null)
        }
        _ => Err(anyhow!("unknown op {op:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Fixture, app, echo_plugin, full_manifest};

    async fn op(f: &Fixture, req: Value) -> Result<Value> {
        dispatch(&f.app, &req).await
    }

    async fn op_err(f: &Fixture, req: Value) -> String {
        format!("{:#}", op(f, req).await.expect_err("expected an error"))
    }

    #[tokio::test]
    async fn hello_describes_the_host_and_every_plugin() {
        let f = app(&[full_manifest("full")]);
        let r = op(&f, json!({ "op": "hello" })).await.unwrap();
        assert_eq!(r["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(r["platform"], crate::PLATFORM);
        assert_eq!(r["host"]["relaunch_after_update"], true);
        let p = &r["plugins"][0];
        assert_eq!(p["id"], "full");
        assert_eq!(p["enabled"], true);
        assert_eq!(p["manifest"]["name"], "Plugin full", "the runtime gets the whole manifest");
        assert_eq!(p["settings"]["provider"], "local");
        assert_eq!(p["secrets_set"], json!([]));
        assert_eq!(p["consents"], json!([]));
        assert_eq!(p["endpoints"]["fixed"]["host"], "fixed.example.com");
        assert_eq!(p["endpoints"]["api"]["host"], Value::Null, "no address set yet");
    }

    #[tokio::test]
    async fn secret_values_never_reach_the_ui() {
        let f = app(&[full_manifest("full")]);
        let info =
            op(&f, json!({ "op": "secrets.set", "plugin": "full", "key": "api_key", "value": "sk-live-SECRET" }))
                .await
                .unwrap();
        assert_eq!(info["secrets_set"], json!(["api_key"]));
        for r in [
            info,
            op(&f, json!({ "op": "hello" })).await.unwrap(),
            op(&f, json!({ "op": "plugin.info", "plugin": "full" })).await.unwrap(),
        ] {
            assert!(!r.to_string().contains("sk-live-SECRET"), "{r}");
        }
        let info =
            op(&f, json!({ "op": "secrets.set", "plugin": "full", "key": "api_key", "value": null })).await.unwrap();
        assert_eq!(info["secrets_set"], json!([]));
        assert!(
            op_err(&f, json!({ "op": "secrets.set", "plugin": "full", "key": "provider", "value": "x" }))
                .await
                .contains("no secret setting")
        );
    }

    #[tokio::test]
    async fn settings_set_returns_fresh_info_and_moves_endpoints() {
        let f = app(&[full_manifest("full")]);
        let info = op(
            &f,
            json!({ "op": "settings.set", "plugin": "full", "key": "api_url", "value": "https://api.example.com/v1" }),
        )
        .await
        .unwrap();
        assert_eq!(info["settings"]["api_url"], "https://api.example.com/v1");
        assert_eq!(info["endpoints"]["api"]["host"], "api.example.com");
        assert!(
            op_err(&f, json!({ "op": "settings.set", "plugin": "full", "key": "api_key", "value": "x" }))
                .await
                .contains("no plain setting")
        );
        assert!(
            op_err(&f, json!({ "op": "settings.set", "plugin": "full", "value": 1 })).await.contains("missing key")
        );
    }

    #[tokio::test]
    async fn settings_changes_reach_a_running_backend() {
        let f = echo_plugin("echo");
        op(&f, json!({ "op": "backend.call", "plugin": "echo", "method": "echo", "params": {} })).await.unwrap();
        op(&f, json!({ "op": "settings.set", "plugin": "echo", "key": "mode", "value": "live" })).await.unwrap();
        let s = op(&f, json!({ "op": "backend.call", "plugin": "echo", "method": "settings" })).await.unwrap();
        assert_eq!(s["mode"], "live");
        backend::stop_all(&f.app).await;
    }

    #[tokio::test]
    async fn turning_a_plugin_off_stops_it_and_blocks_its_backend() {
        let f = echo_plugin("echo");
        op(&f, json!({ "op": "backend.call", "plugin": "echo", "method": "echo" })).await.unwrap();
        let info = op(&f, json!({ "op": "plugin.enable", "plugin": "echo", "enabled": false })).await.unwrap();
        assert_eq!(info["enabled"], false);
        assert!(f.app.backends.lock().await.is_empty(), "its backend was stopped");
        assert!(
            op_err(&f, json!({ "op": "backend.call", "plugin": "echo", "method": "echo" }))
                .await
                .contains("turned off")
        );
        assert!(!f.reopen().is_enabled("echo"), "the choice is saved");

        op(&f, json!({ "op": "plugin.enable", "plugin": "echo", "enabled": true })).await.unwrap();
        assert!(op(&f, json!({ "op": "backend.call", "plugin": "echo", "method": "echo" })).await.is_ok());
        backend::stop_all(&f.app).await;
    }

    #[tokio::test]
    async fn store_ops_round_trip() {
        let f = app(&[full_manifest("full")]);
        assert_eq!(op(&f, json!({ "op": "store.get", "plugin": "full", "key": "k" })).await.unwrap(), Value::Null);
        op(&f, json!({ "op": "store.set", "plugin": "full", "key": "k", "value": [1, "two"] })).await.unwrap();
        assert_eq!(
            op(&f, json!({ "op": "store.get", "plugin": "full", "key": "k" })).await.unwrap(),
            json!([1, "two"])
        );
        op(&f, json!({ "op": "store.clear", "plugin": "full" })).await.unwrap();
        assert_eq!(op(&f, json!({ "op": "store.get", "plugin": "full", "key": "k" })).await.unwrap(), Value::Null);
    }

    #[tokio::test]
    async fn consent_grant_and_revoke() {
        let f = app(&[full_manifest("full")]);
        let info = op(
            &f,
            json!({ "op": "consent.grant", "plugin": "full", "endpoint": "fixed", "host": "fixed.example.com" }),
        )
        .await
        .unwrap();
        assert_eq!(info["consents"][0]["host"], "fixed.example.com");
        assert!(
            op_err(&f, json!({ "op": "consent.grant", "plugin": "full", "endpoint": "nope", "host": "h" }))
                .await
                .contains("declares no endpoint")
        );
        assert!(
            op_err(&f, json!({ "op": "consent.grant", "plugin": "full", "endpoint": "fixed" }))
                .await
                .contains("missing host")
        );
        let info = op(
            &f,
            json!({ "op": "consent.revoke", "plugin": "full", "endpoint": "fixed", "host": "fixed.example.com" }),
        )
        .await
        .unwrap();
        assert_eq!(info["consents"], json!([]));
    }

    #[tokio::test]
    async fn host_settings() {
        let f = app(&[]);
        op(&f, json!({ "op": "host.set", "key": "relaunch_after_update", "value": false })).await.unwrap();
        assert!(!f.reopen().config.lock().unwrap().relaunch_after_update);
        assert!(
            op_err(&f, json!({ "op": "host.set", "key": "debug", "value": true }))
                .await
                .contains("unknown host setting")
        );
    }

    #[tokio::test]
    async fn unknown_ops_and_plugins_are_errors() {
        let f = app(&[full_manifest("full")]);
        assert!(op_err(&f, json!({ "op": "shell.exec" })).await.contains("unknown op"));
        assert!(op_err(&f, json!({})).await.contains("unknown op"));
        assert!(op_err(&f, json!({ "op": "plugin.info", "plugin": "ghost" })).await.contains("unknown plugin"));
        assert!(op_err(&f, json!({ "op": "plugin.enable", "plugin": "ghost" })).await.contains("unknown plugin"));
    }

    #[tokio::test]
    async fn emit_without_a_signal_window_is_a_no_op() {
        let f = app(&[]);
        emit(&f.app, "full", "progress", json!({ "pct": 1 })).await;
    }
}
