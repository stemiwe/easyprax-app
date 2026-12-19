//! Development only: serves `Core::dispatch` over HTTP on 127.0.0.1 so `npm run smoke:core` can drive the real
//! core from a headless browser (the UI build then talks to it instead of the mock, see `VITE_CORE_BRIDGE` in
//! `client/src/lib/api.ts`). It has no authentication: never run it on real data, never ship it.
//!
//!   EASYPRAX_BRIDGE_TOKEN=<random> easyprax-bridge <data-dir> <port>      (header X-Bridge-Token on every call)
//!   POST /core  {"cmd": "...", "args": {...}}  ->  {"ok": <result>} | {"err": {"code", "message"}}

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use easyprax_core::{Core, Host};
use serde_json::{json, Value};
use tiny_http::{Header, Method, Response, Server};

#[derive(Default)]
struct MemoryClipboard(Mutex<Option<String>>);

impl Host for MemoryClipboard {
    fn clipboard_set(&self, text: &str) -> Result<(), String> {
        *self.0.lock().unwrap() = Some(text.to_string());
        Ok(())
    }

    fn clipboard_get(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(dir), Some(port)) = (args.next(), args.next()) else {
        eprintln!("usage: easyprax-bridge <data-dir> <port>");
        std::process::exit(2);
    };
    // Any web page in a browser on this machine could otherwise call the core while the bridge runs.
    let token = std::env::var("EASYPRAX_BRIDGE_TOKEN").unwrap_or_default();
    if token.len() < 16 {
        eprintln!("EASYPRAX_BRIDGE_TOKEN (at least 16 characters) must be set");
        std::process::exit(2);
    }
    let core = Arc::new(Core::new(dir.into(), Arc::new(MemoryClipboard::default())).expect("core"));
    let ticker = core.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        ticker.tick();
    });
    let server = Arc::new(Server::http(format!("127.0.0.1:{port}")).expect("listen"));
    println!("bridge ready on http://127.0.0.1:{port}");
    let cors = [
        Header::from_bytes("Access-Control-Allow-Origin", "*").unwrap(),
        Header::from_bytes("Access-Control-Allow-Headers", "content-type, x-bridge-token").unwrap(),
        Header::from_bytes("Content-Type", "application/json").unwrap(),
    ];
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let (server, core, cors, token) = (server.clone(), core.clone(), cors.clone(), token.clone());
            std::thread::spawn(move || loop {
                let Ok(mut request) = server.recv() else { break };
                let mut body = String::new();
                let authorised = request
                    .headers()
                    .iter()
                    .any(|h| h.field.equiv("X-Bridge-Token") && h.value.as_str() == token);
                let answer = if *request.method() != Method::Post {
                    json!({}) // CORS preflight
                } else if !authorised {
                    json!({"err": {"code": "forbidden", "message": "bridge token missing or wrong"}})
                } else if request.as_reader().take(64 << 20).read_to_string(&mut body).is_err() {
                    json!({"err": {"code": "invalid", "message": "unreadable body"}})
                } else {
                    let call: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let cmd = call["cmd"].as_str().unwrap_or("");
                    match cmd {
                        // The self-updater lives in the Tauri shell; the bridge answers like a build with nothing newer.
                        "update_check" => json!({"ok": {"current": env!("CARGO_PKG_VERSION"), "available": null}}),
                        "update_status" => json!({"ok": {"phase": "idle", "downloaded": 0, "total": null, "error": ""}}),
                        "update_install" => json!({"err": {"code": "update_failed", "message": "Updates gibt es nur in der installierten Anwendung."}}),
                        "update_channel" => json!({"ok": {"channel": "stable"}}),
                        "update_channel_set" => json!({"err": {"code": "update_failed", "message": "Updates gibt es nur in der installierten Anwendung."}}),
                        // Dictation also lives in the shell; the bridge answers like a device without a model.
                        "dictation_models" => json!({"ok": {"models": [], "active": null, "download": {"model": null, "running": false, "downloaded": 0, "total": null, "error": ""}, "cpu_supported": true}}),
                        "dictation_state" | "dictation_cancel" => json!({"ok": {"phase": "idle"}}),
                        c if c.starts_with("dictation_") => json!({"err": {"code": "unavailable", "message": "Diktat gibt es nur in der installierten Anwendung."}}),
                        _ => match core.dispatch(cmd, call["args"].clone()) {
                            Ok(result) => json!({ "ok": result }),
                            Err(e) => json!({ "err": e }),
                        },
                    }
                };
                let mut response = Response::from_string(answer.to_string());
                for h in &cors {
                    response.add_header(h.clone());
                }
                let _ = request.respond(response);
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
}
