//! The link for JavaScript. Values cross as JSON strings; the page keeps the
//! device key (hex) and the paired Macs.

use std::rc::Rc;
use std::time::Duration;

use js_sys::Promise;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use crate::{Device, Incoming, Session};

fn js_err(e: anyhow::Error) -> JsValue {
    JsError::new(&format!("{e:#}")).into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    let s = s.trim();
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// This browser on the network.
#[wasm_bindgen]
pub struct CsDevice(Rc<Device>);

#[wasm_bindgen]
impl CsDevice {
    /// Start with the saved key (hex), or a new identity when there's none.
    /// `relay`: a relay you host, by its URL, or `{"urls": [...], "token"?}`
    /// JSON (the Mac's own relay); none: n0's public relays.
    pub fn start(secret_hex: Option<String>, relay: Option<String>) -> Promise {
        future_to_promise(async move {
            let secret = secret_hex.as_deref().and_then(unhex);
            let relays = match relay.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) {
                None => crate::RelayChoice::N0,
                Some(j) if j.starts_with('{') => crate::RelayChoice::Own(serde_json::from_str(&j).map_err(|e| js_err(e.into()))?),
                Some(url) => crate::RelayChoice::Own(crate::Relays { urls: vec![url], token: None }),
            };
            let device = Device::start_relays(secret, relays).await.map_err(js_err)?;
            Ok(CsDevice(Rc::new(device)).into())
        })
    }

    /// The relay the dialer should use to reach the browser showing `code`
    /// (its own relay's URL), or `undefined` for the public ones.
    pub fn relay_of(code: String) -> Option<String> {
        match crate::Relay::of_code(&code) {
            crate::Relay::Own(url) => Some(url),
            _ => None,
        }
    }

    /// Leave the network (before starting again on another relay).
    pub fn shutdown(&self) -> Promise {
        let device = self.0.clone();
        future_to_promise(async move {
            device.shutdown().await;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// The own relay a pairing code's Mac uses (`{"urls", "token"?}` JSON), or
    /// `undefined` when it's on n0's public relays or the code isn't valid.
    pub fn relays_in_code(code: String) -> Option<String> {
        let invite = crate::Invite::decode(&code).ok()?;
        let relays = crate::own_relays_of(&invite.addr, invite.relay_token)?;
        serde_json::to_string(&relays).ok()
    }

    /// Leave the network (before starting again on other relays).
    pub fn close(&self) -> Promise {
        let device = self.0.clone();
        future_to_promise(async move {
            device.close().await;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Connected to its relay now: agents can reach this browser.
    pub fn relay_up(&self) -> bool {
        self.0.relay_up()
    }

    /// The key to keep (hex).
    pub fn secret(&self) -> String {
        hex(&self.0.secret())
    }

    pub fn id(&self) -> String {
        self.0.id()
    }

    /// Pair with the Mac showing `code`: `{"id", "name", "addr"}` as JSON.
    pub fn pair(&self, code: String, name: String) -> Promise {
        let device = self.0.clone();
        future_to_promise(async move {
            let mac = device.pair(&code, &name).await.map_err(js_err)?;
            Ok(JsValue::from_str(
                &serde_json::to_string(&mac).map_err(|e| js_err(e.into()))?,
            ))
        })
    }

    /// Connect to a paired Mac (its `addr` as JSON), giving up after `limit_ms`.
    pub fn connect(&self, addr_json: String, limit_ms: u32) -> Promise {
        let device = self.0.clone();
        future_to_promise(async move {
            let addr = serde_json::from_str(&addr_json).map_err(|e| js_err(e.into()))?;
            let session = device
                .connect(&addr, Duration::from_millis(limit_ms.into()))
                .await
                .map_err(js_err)?;
            Ok(CsSession(Rc::new(session)).into())
        })
    }
}

#[wasm_bindgen]
impl CsDevice {
    /// Take agents' connections; this browser's connection code (`csb1.`).
    pub fn listen(&self, token: String, name: String) -> Promise {
        let device = self.0.clone();
        future_to_promise(async move { Ok(JsValue::from_str(&device.listen(&token, &name).await.map_err(js_err)?)) })
    }

    /// The next agent with the current code (a `CsAgent`), or `undefined` once closed.
    pub fn accept(&self) -> Promise {
        let device = self.0.clone();
        future_to_promise(async move {
            Ok(match device.accept().await {
                Some(agent) => CsAgent(Rc::new(agent)).into(),
                None => JsValue::UNDEFINED,
            })
        })
    }

    /// Connect to the browser showing `code` as `client`: `[CsSession, browser name]`.
    pub fn dial(&self, code: String, client: String, limit_ms: u32) -> Promise {
        let device = self.0.clone();
        future_to_promise(async move {
            let (session, name) =
                device.dial(&code, &client, Duration::from_millis(limit_ms.into())).await.map_err(js_err)?;
            let out = js_sys::Array::new();
            out.push(&CsSession(Rc::new(session)).into());
            out.push(&JsValue::from_str(&name));
            Ok(out.into())
        })
    }
}

/// An agent connected to this browser.
#[wasm_bindgen]
pub struct CsAgent(Rc<Incoming>);

#[wasm_bindgen]
impl CsAgent {
    pub fn peer(&self) -> String {
        self.0.peer().to_string()
    }

    pub fn client(&self) -> String {
        self.0.client().to_string()
    }

    /// The next request `{"id","name","args"}` as JSON, or `undefined` when the agent left.
    pub fn next_request(&self) -> Promise {
        let agent = self.0.clone();
        future_to_promise(async move {
            Ok(match agent.next_request().await {
                Some(v) => JsValue::from_str(&v.to_string()),
                None => JsValue::UNDEFINED,
            })
        })
    }

    /// Answer request `id`: with `ok`, `value_json` is the value; else it is the error message.
    pub fn reply(&self, id: u32, ok: bool, value_json: String) -> Promise {
        let agent = self.0.clone();
        future_to_promise(async move {
            let answer = if ok {
                Ok(serde_json::from_str(&value_json).map_err(|e| js_err(e.into()))?)
            } else {
                Err(value_json)
            };
            agent.reply(id.into(), answer).await.map_err(js_err)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    pub fn close(&self) {
        self.0.close();
    }
}

/// One connection to a paired Mac.
#[wasm_bindgen]
pub struct CsSession(Rc<Session>);

#[wasm_bindgen]
impl CsSession {
    /// A session command; its result as JSON. `limit_ms` 0: the usual wait.
    pub fn call(&self, name: String, args_json: String, limit_ms: u32) -> Promise {
        let session = self.0.clone();
        future_to_promise(async move {
            let args = serde_json::from_str(&args_json).map_err(|e| js_err(e.into()))?;
            let limit = (limit_ms > 0).then(|| Duration::from_millis(limit_ms.into()));
            let value = session.call(&name, args, limit).await.map_err(js_err)?;
            Ok(JsValue::from_str(&value.to_string()))
        })
    }

    /// The next pushed event as JSON, or `undefined` when the connection is over.
    pub fn next_event(&self) -> Promise {
        let session = self.0.clone();
        future_to_promise(async move {
            Ok(match session.next_event().await {
                Some(event) => JsValue::from_str(&event.to_string()),
                None => JsValue::UNDEFINED,
            })
        })
    }

    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    pub fn was_refused(&self) -> bool {
        self.0.was_refused()
    }

    pub fn close(&self) {
        self.0.close();
    }
}
