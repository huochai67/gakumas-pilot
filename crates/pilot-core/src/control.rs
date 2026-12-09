use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use pilot_protocol::{ControlRequest, ControlResponse};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tracing::{info, warn};

use crate::error::{PilotError, PilotResult};

pub type ControlHandler = Arc<
    dyn Fn(ControlRequest) -> Pin<Box<dyn Future<Output = ControlResponse> + Send>> + Send + Sync,
>;

/// Embedded local TCP NDJSON control server inside Tauri GUI so `gkpilot` CLI
/// automatically attaches to the active GUI session instead of contending on the bridge.
pub struct ControlServer {
    addr: String,
}

impl ControlServer {
    pub fn new(addr: impl Into<String>) -> Self {
        Self { addr: addr.into() }
    }

    pub async fn spawn(self, handler: ControlHandler) -> PilotResult<tokio::task::JoinHandle<()>> {
        let listener = TcpListener::bind(&self.addr).await?;
        info!(addr = %self.addr, "local control server listening");
        let handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let h = Arc::clone(&handler);
                tokio::spawn(async move {
                    let (r, mut w) = stream.into_split();
                    let mut reader = BufReader::new(r);
                    let mut line = String::new();
                    if let Ok(n) = reader.read_line(&mut line).await {
                        if n == 0 {
                            return;
                        }
                        let resp = match serde_json::from_str::<ControlRequest>(line.trim()) {
                            Ok(req) => (h)(req).await,
                            Err(e) => {
                                ControlResponse::err("INVALID_REQUEST", format!("bad json: {e}"))
                            }
                        };
                        if let Ok(mut out) = serde_json::to_string(&resp) {
                            out.push('\n');
                            if let Err(e) = w.write_all(out.as_bytes()).await {
                                warn!("control write failed: {e}");
                            }
                        }
                    }
                });
            }
        });
        Ok(handle)
    }
}

/// Client used by `gkpilot` CLI to detect & attach to a running Tauri GUI instance.
pub struct ControlClient {
    addr: String,
}

impl ControlClient {
    pub fn new(addr: impl Into<String>) -> Self {
        Self { addr: addr.into() }
    }

    pub async fn is_gui_online(&self) -> bool {
        match tokio::time::timeout(Duration::from_millis(200), self.send(ControlRequest::Ping))
            .await
        {
            Ok(Ok(r)) => r.ok,
            _ => false,
        }
    }

    pub async fn send(&self, req: ControlRequest) -> PilotResult<ControlResponse> {
        let stream = TcpStream::connect(&self.addr).await.map_err(|e| {
            PilotError::Other(format!("control connect {}: {e}", self.addr))
        })?;
        let (r, mut w) = stream.into_split();
        let mut line = serde_json::to_string(&req)?;
        line.push('\n');
        w.write_all(line.as_bytes()).await?;
        w.flush().await?;

        let mut reader = BufReader::new(r);
        let mut resp_line = String::new();
        reader.read_line(&mut resp_line).await?;
        let resp: ControlResponse = serde_json::from_str(resp_line.trim())?;
        Ok(resp)
    }
}
