use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use pilot_protocol::{
    BridgeEvent, BridgeHello, ExecutionBoundary, RequestMessage, ResponseMessage, WireMessage,
    PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::TcpStream;
use tokio::sync::{broadcast, oneshot, Mutex, RwLock};
use tracing::{debug, info, warn};

use crate::error::{PilotError, PilotResult};

/// Unified abstraction over how `gakumas-pilot` talks to the game client.
///
/// v1 implements `BepInExTcpBackend` (in-process C# bridge over TCP NDJSON);
/// future backends (pure vision Win32/ADB or headless protocol) implement this same trait.
#[async_trait]
pub trait GameBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn addr(&self) -> String;
    fn is_connected(&self) -> bool;
    async fn connect(&self) -> PilotResult<BridgeHello>;
    async fn disconnect(&self);
    async fn call(&self, method: &str, params: Value, timeout_ms: u64)
        -> PilotResult<ResponseMessage>;
    fn subscribe_events(&self) -> broadcast::Receiver<BridgeEvent>;
}

/// Full-duplex localhost TCP + NDJSON client talking to `GakumasPilotBridge.dll`.
pub struct BepInExTcpBackend {
    addr: String,
    connected: Arc<AtomicBool>,
    next_id: AtomicU64,
    writer: Arc<Mutex<Option<OwnedWriteHalf>>>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<ResponseMessage>>>>,
    hello: Arc<RwLock<Option<BridgeHello>>>,
    events_tx: broadcast::Sender<BridgeEvent>,
}

impl BepInExTcpBackend {
    pub fn new(addr: impl Into<String>) -> Self {
        let (events_tx, _) = broadcast::channel(256);
        Self {
            addr: addr.into(),
            connected: Arc::new(AtomicBool::new(false)),
            next_id: AtomicU64::new(1),
            writer: Arc::new(Mutex::new(None)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            hello: Arc::new(RwLock::new(None)),
            events_tx,
        }
    }

    pub async fn last_hello(&self) -> Option<BridgeHello> {
        self.hello.read().await.clone()
    }
}

#[async_trait]
impl GameBackend for BepInExTcpBackend {
    fn backend_name(&self) -> &'static str {
        "bepinex_tcp_ndjson"
    }

    fn addr(&self) -> String {
        self.addr.clone()
    }

    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    async fn connect(&self) -> PilotResult<BridgeHello> {
        let mut writer = self.writer.lock().await;
        if writer.is_some() {
            return self.last_hello().await.ok_or_else(|| {
                PilotError::BridgeDisconnected("connection has no handshake".into())
            });
        }
        let stream = TcpStream::connect(&self.addr).await.map_err(|e| {
            PilotError::BridgeDisconnected(format!("connect {}: {e}", self.addr))
        })?;
        let _ = stream.set_nodelay(true);
        let (read_half, write_half) = stream.into_split();

        // Do not publish a writable connection until the bridge can enforce the
        // requested item, currency and foreground layer on the Unity thread.
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(3), reader.read_line(&mut line))
            .await
            .map_err(|_| PilotError::BridgeDisconnected("bridge hello timed out".into()))??;
        let Ok(WireMessage::Hello(hello)) = WireMessage::from_ndjson_line(&line) else {
            return Err(PilotError::BridgeDisconnected("expected bridge hello".into()));
        };
        if hello.protocol_version != PROTOCOL_VERSION {
            return Err(PilotError::BridgeDisconnected(format!(
                "bridge protocol {}, expected {PROTOCOL_VERSION}; update GakumasPilotBridge.dll and restart the game",
                hello.protocol_version
            )));
        }
        *self.hello.write().await = Some(hello.clone());
        *writer = Some(write_half);
        self.connected.store(true, Ordering::SeqCst);

        let connected_flag = Arc::clone(&self.connected);
        let pending = Arc::clone(&self.pending);
        let events_tx = self.events_tx.clone();
        let writer_ref = Arc::clone(&self.writer);

        tokio::spawn(async move {
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) => {
                        info!("bridge TCP stream closed by peer");
                        break;
                    }
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match WireMessage::from_ndjson_line(trimmed) {
                            Ok(WireMessage::Response(resp)) => {
                                if let Some(tx) = pending.lock().await.remove(&resp.id) {
                                    let _ = tx.send(resp);
                                }
                            }
                            Ok(WireMessage::Event(ev)) => {
                                debug!(seq = ev.seq, kind = ?ev.kind, "bridge push event");
                                let _ = events_tx.send(ev);
                            }
                            Ok(WireMessage::Pong { .. }) => {}
                            Ok(other) => {
                                debug!("ignoring unexpected wire frame: {other:?}");
                            }
                            Err(e) => {
                                warn!("malformed NDJSON from bridge: {e} (line={trimmed})");
                            }
                        }
                    }
                    Err(e) => {
                        warn!("bridge TCP read error: {e}");
                        break;
                    }
                }
            }
            connected_flag.store(false, Ordering::SeqCst);
            *writer_ref.lock().await = None;
            // Fail any in-flight waiters cleanly.
            let mut map = pending.lock().await;
            map.clear();
        });

        Ok(hello)
    }

    async fn disconnect(&self) {
        self.connected.store(false, Ordering::SeqCst);
        if let Some(mut w) = self.writer.lock().await.take() {
            let _ = w.shutdown().await;
        }
        self.pending.lock().await.clear();
    }

    async fn call(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> PilotResult<ResponseMessage> {
        if !self.is_connected() {
            return Err(PilotError::BridgeDisconnected(format!(
                "not connected to {}",
                self.addr
            )));
        }

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let frame = WireMessage::Request(RequestMessage {
            id,
            method: method.to_string(),
            params,
            timeout_ms,
        });
        let line = frame.to_ndjson_line()?;

        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);

        {
            let mut w_guard = self.writer.lock().await;
            let Some(w) = w_guard.as_mut() else {
                self.pending.lock().await.remove(&id);
                return Err(PilotError::BridgeDisconnected("writer closed".into()));
            };
            if let Err(e) = w.write_all(line.as_bytes()).await {
                self.pending.lock().await.remove(&id);
                self.connected.store(false, Ordering::SeqCst);
                return Err(PilotError::BridgeDisconnected(format!("write failed: {e}")));
            }
            let _ = w.flush().await;
        }

        // Wait slightly longer than bridge-side timeout so the bridge can report `not_started` vs `dispatched`.
        let client_wait = Duration::from_millis(timeout_ms.saturating_add(1500));
        match tokio::time::timeout(client_wait, rx).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(_)) => Err(PilotError::BridgeDisconnected(
                "bridge closed while awaiting response".into(),
            )),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(PilotError::BridgeTimeout {
                    method: method.to_string(),
                    execution: ExecutionBoundary::Dispatched,
                    message: format!("timed out after {}ms awaiting bridge response", timeout_ms),
                })
            }
        }
    }

    fn subscribe_events(&self) -> broadcast::Receiver<BridgeEvent> {
        self.events_tx.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn handshake_rejects_unversioned_and_incompatible_bridges_before_any_actions() {
        for version in [None, Some(1), Some(PROTOCOL_VERSION)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let backend = BepInExTcpBackend::new(listener.local_addr().unwrap().to_string());
            let server = async {
                let (mut stream, _) = listener.accept().await.unwrap();
                if let Some(version) = version {
                    let line = WireMessage::Hello(BridgeHello {
                        protocol_version: version, plugin_version: "test".into(),
                        app_version: String::new(), master_hash: String::new(), pid: 1,
                    }).to_ndjson_line().unwrap();
                    stream.write_all(line.as_bytes()).await.unwrap();
                } else {
                    stream.shutdown().await.unwrap();
                }
                stream
            };
            let (result, _stream) = tokio::join!(backend.connect(), server);
            assert_eq!(result.is_ok(), version == Some(PROTOCOL_VERSION));
            assert_eq!(backend.is_connected(), result.is_ok());
            if result.is_err() {
                assert!(matches!(backend.call("sheet_confirm", json!({}), 1).await,
                    Err(PilotError::BridgeDisconnected(_))));
            }
        }
    }
}

/// Deterministic in-memory mock backend for offline Rust & Lua unit tests.
pub struct MockBackend {
    connected: AtomicBool,
    handlers: Mutex<HashMap<String, Value>>,
    calls: Mutex<Vec<(String, Value)>>,
    events_tx: broadcast::Sender<BridgeEvent>,
}

impl MockBackend {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(64);
        let mut map = HashMap::new();
        map.insert(
            "state".into(),
            json!({
                "source": "memory",
                "userId": "mock-user",
                "userName": "Producer",
                "screen": "home",
                "screenState": "HomeTop",
                "topLayer": "(none)",
                "layersActive": false,
                "loading": false,
                "errorSheetActive": false,
                "advActive": false,
                "maintenance": "",
                "masterHash": "mock-hash-001",
                "frameCount": 100,
                "tsMs": 1765240000000i64
            }),
        );
        map.insert(
            "daily_state".into(),
            json!({
                "works": [
                    {
                        "workType": "MiniLive",
                        "name": "ミニライブ",
                        "state": "Completed",
                        "characterId": "hski",
                        "characterName": "花海咲季",
                        "level": 3,
                        "durationMinutes": 240,
                        "startedTime": 0,
                        "remainingSeconds": 0,
                        "skipCount": 0,
                        "totalFinishCount": 10,
                        "fixedIsExcellent": false
                    },
                    {
                        "workType": "LiveStreaming",
                        "name": "ライブ配信",
                        "state": "Acceptable",
                        "characterId": "",
                        "characterName": "",
                        "level": 1,
                        "durationMinutes": 0,
                        "startedTime": 0,
                        "remainingSeconds": 0,
                        "skipCount": 0,
                        "totalFinishCount": 5,
                        "fixedIsExcellent": false
                    }
                ],
                "moneyUnreceived": 5000,
                "moneyUnreceivedElapsedSeconds": 3600,
                "moneyLastReceivedTime": 0,
                "moneyReceivable": true,
                "jewelFree": 12000,
                "jewelPaid": 0,
                "jewelTotal": 12000,
                "error": ""
            }),
        );
        Self {
            connected: AtomicBool::new(true),
            handlers: Mutex::new(map),
            calls: Mutex::new(Vec::new()),
            events_tx,
        }
    }

    pub async fn set_response(&self, method: impl Into<String>, value: Value) {
        self.handlers.lock().await.insert(method.into(), value);
    }

    pub async fn recorded_calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().await.clone()
    }

    pub fn emit_event(&self, ev: BridgeEvent) {
        let _ = self.events_tx.send(ev);
    }
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl GameBackend for MockBackend {
    fn backend_name(&self) -> &'static str {
        "mock"
    }

    fn addr(&self) -> String {
        "mock://local".into()
    }

    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    async fn connect(&self) -> PilotResult<BridgeHello> {
        self.connected.store(true, Ordering::Relaxed);
        Ok(BridgeHello {
            protocol_version: pilot_protocol::PROTOCOL_VERSION,
            plugin_version: "mock-0.1.0".into(),
            app_version: "mock".into(),
            master_hash: "mock-hash-001".into(),
            pid: 0,
        })
    }

    async fn disconnect(&self) {
        self.connected.store(false, Ordering::Relaxed);
    }

    async fn call(
        &self,
        method: &str,
        params: Value,
        _timeout_ms: u64,
    ) -> PilotResult<ResponseMessage> {
        self.calls
            .lock()
            .await
            .push((method.to_string(), params.clone()));
        let res = self
            .handlers
            .lock()
            .await
            .get(method)
            .cloned()
            .unwrap_or_else(|| json!({"message": format!("mock ok: {method}")}));
        Ok(ResponseMessage {
            id: 0,
            ok: true,
            execution: ExecutionBoundary::Completed,
            result: res,
            error: None,
        })
    }

    fn subscribe_events(&self) -> broadcast::Receiver<BridgeEvent> {
        self.events_tx.subscribe()
    }
}
