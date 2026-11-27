//! The link for JavaScript. Values cross as JSON strings; the page keeps the
//! device key (hex) and the paired Macs.

use std::rc::Rc;
use std::time::Duration;

use js_sys::Promise;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use crate::{Device, Session};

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
    /// `relays_json` (`{"urls": [...], "token"?}`) uses your own relay instead
    /// of n0's public ones.
    pub fn start(secret_hex: Option<String>, relays_json: Option<String>) -> Promise {
        future_to_promise(async move {
            let secret = secret_hex.as_deref().and_then(unhex);
            let relays = match relays_json.as_deref().filter(|j| !j.is_empty()) {
                None => crate::RelayChoice::N0,
                Some(j) => crate::RelayChoice::Own(serde_json::from_str(j).map_err(|e| js_err(e.into()))?),
            };
            let device = Device::start_relays(secret, relays).await.map_err(js_err)?;
            Ok(CsDevice(Rc::new(device)).into())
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
