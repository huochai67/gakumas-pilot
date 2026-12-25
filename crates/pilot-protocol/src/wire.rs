use serde::{Deserialize, Serialize};
use serde_json::Value;

// v2 requires structured daily actions and target-bound confirmations.
pub const PROTOCOL_VERSION: u32 = 2;

/// Execution boundary reported by the bridge for every command response.
///
/// Mirrors the proven safety contract: a timeout or failure with `NotStarted`
/// guarantees the Unity main thread never executed the mutation, whereas `Dispatched`
/// means the side effect may already have happened and callers MUST re-read state
/// instead of blindly retrying.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionBoundary {
    Completed,
    NotStarted,
    Dispatched,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeHello {
    pub protocol_version: u32,
    pub plugin_version: String,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub master_hash: String,
    pub pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestMessage {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_timeout_ms() -> u64 {
    10_000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseMessage {
    pub id: u64,
    pub ok: bool,
    pub execution: ExecutionBoundary,
    #[serde(default)]
    pub result: Value,
    #[serde(default)]
    pub error: Option<ResponseError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeEventKind {
    StateChanged,
    LoadingChanged,
    LayerChanged,
    ErrorSheet,
    AdvChanged,
    ExamTurnReady,
    PvpFormationApplied,
    Heartbeat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeEvent {
    pub seq: u64,
    pub ts_ms: i64,
    pub kind: BridgeEventKind,
    #[serde(default)]
    pub payload: Value,
}

/// Top-level NDJSON frame exchanged over the localhost TCP stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WireMessage {
    Hello(BridgeHello),
    Ping {
        id: u64,
        ts_ms: i64,
    },
    Pong {
        id: u64,
        ts_ms: i64,
        main_thread_alive: bool,
        frame_count: u64,
    },
    Request(RequestMessage),
    Response(ResponseMessage),
    Event(BridgeEvent),
}

impl WireMessage {
    pub fn to_ndjson_line(&self) -> Result<String, serde_json::Error> {
        let mut line = serde_json::to_string(self)?;
        line.push('\n');
        Ok(line)
    }

    pub fn from_ndjson_line(line: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(line.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roundtrip_request_and_response_ndjson() {
        let req = WireMessage::Request(RequestMessage {
            id: 7,
            method: "screen_goto".into(),
            params: json!({"screen": "home"}),
            timeout_ms: 8000,
        });
        let line = req.to_ndjson_line().unwrap();
        assert!(line.ends_with('\n'));
        let parsed = WireMessage::from_ndjson_line(&line).unwrap();
        match parsed {
            WireMessage::Request(r) => {
                assert_eq!(r.id, 7);
                assert_eq!(r.method, "screen_goto");
                assert_eq!(r.params["screen"], "home");
            }
            other => panic!("unexpected frame: {other:?}"),
        }

        let resp = WireMessage::Response(ResponseMessage {
            id: 7,
            ok: false,
            execution: ExecutionBoundary::NotStarted,
            result: Value::Null,
            error: Some(ResponseError {
                code: "GAME_TIMEOUT".into(),
                message: "queue timeout".into(),
            }),
        });
        let rline = resp.to_ndjson_line().unwrap();
        let rparsed = WireMessage::from_ndjson_line(&rline).unwrap();
        match rparsed {
            WireMessage::Response(r) => {
                assert!(!r.ok);
                assert_eq!(r.execution, ExecutionBoundary::NotStarted);
                assert_eq!(r.error.unwrap().code, "GAME_TIMEOUT");
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}
