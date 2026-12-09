//! The engine's API called in-process (no socket): the same request path loopback HTTP takes,
//! answered the way `requestJSON` in electron/main.js reads it.

use std::sync::Arc;

use phang_server::server::Engine;
use serde_json::Value;

#[derive(Clone)]
pub struct EngineApi {
    pub engine: Arc<Engine>,
}

impl EngineApi {
    pub async fn get(&self, path: &str) -> Result<Value, String> {
        let (status, body) = self.engine.call("GET", path, None).await;
        parse_response(status, &body)
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        let (status, out) = self
            .engine
            .call("POST", path, Some(body.to_string().into_bytes()))
            .await;
        parse_response(status, &out)
    }
}

/// main.js `requestJSON`: JSON body (or null), and status ≥ 400 is an error carrying the API's
/// `error.message` or `HTTP <status>`.
pub fn parse_response(status: u16, body: &[u8]) -> Result<Value, String> {
    let parsed: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    if status >= 400 {
        let msg = parsed
            .pointer("/error/message")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .map_or_else(|| format!("HTTP {status}"), str::to_string);
        return Err(msg);
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn responses() {
        assert_eq!(
            parse_response(200, br#"{"ok":true}"#),
            Ok(json!({"ok": true}))
        );
        assert_eq!(parse_response(204, b""), Ok(Value::Null));
        assert_eq!(
            parse_response(
                404,
                br#"{"error":{"code":"SESSION_NOT_LIVE","message":"not live"}}"#
            ),
            Err("not live".to_string())
        );
        assert_eq!(parse_response(500, b"oops"), Err("HTTP 500".to_string()));
    }
}
