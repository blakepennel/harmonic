//! Attaches to Signal, injects the runtime and plugin UIs, and serves the runtime's requests.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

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
        if app.is_enabled(plugin) {
            Ok(())
        } else {
            Err(anyhow!("{plugin} is turned off"))
        }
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
