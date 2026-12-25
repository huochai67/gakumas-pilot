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
                tokio::spawn(serve_request(stream, Arc::clone(&handler)));
            }
        });
        Ok(handle)
    }
}

async fn serve_request(
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    handler: ControlHandler,
) {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    if !matches!(stream.read_line(&mut line).await, Ok(n) if n > 0) {
        return;
    }
    let req = serde_json::from_str::<ControlRequest>(line.trim());
    drop(line);
    let resp = match req {
        Ok(req @ (ControlRequest::Contest { .. } | ControlRequest::ContestOptimizeLive { .. })) => {
            // One request per connection. EOF or a reset drops this handler,
            // its task lock and the CPU worker's owner. Never abandon writes.
            let mut sink = tokio::io::sink();
            tokio::select! {
                biased;
                _ = tokio::io::copy_buf(&mut stream, &mut sink) => return,
                response = handler(req) => response,
            }
        }
        Ok(req) => handler(req).await,
        Err(e) => ControlResponse::err("INVALID_REQUEST", format!("bad json: {e}")),
    };
    if let Ok(mut out) = serde_json::to_string(&resp) {
        out.push('\n');
        if let Err(e) = stream.get_mut().write_all(out.as_bytes()).await {
            warn!("control write failed: {e}");
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::{Mutex, Notify};

    #[tokio::test]
    async fn disconnect_releases_contest_handler_and_task_lock() {
        let (mut client, server) = tokio::io::duplex(1024);
        let lock = Arc::new(Mutex::new(()));
        let started = Arc::new(Notify::new());
        let handler: ControlHandler = {
            let lock = Arc::clone(&lock);
            let started = Arc::clone(&started);
            Arc::new(move |_| {
                let lock = Arc::clone(&lock);
                let started = Arc::clone(&started);
                Box::pin(async move {
                    let _task = lock.lock().await;
                    started.notify_one();
                    std::future::pending().await
                })
            })
        };
        let server = tokio::spawn(serve_request(server, handler));
        client.write_all(b"{\"op\":\"contest\",\"request\":{}}\n").await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            started.notified().await;
            drop(client);
            server.await.unwrap();
        }).await.unwrap();
        assert!(lock.try_lock().is_ok());
    }

    #[tokio::test]
    async fn disconnect_does_not_abandon_a_dispatched_write() {
        let (mut client, server) = tokio::io::duplex(1024);
        let completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let handler: ControlHandler = {
            let completed = Arc::clone(&completed);
            Arc::new(move |_| {
                let completed = Arc::clone(&completed);
                Box::pin(async move {
                    tokio::task::yield_now().await;
                    completed.store(true, std::sync::atomic::Ordering::Relaxed);
                    ControlResponse::ok(serde_json::Value::Null)
                })
            })
        };
        client.write_all(b"{\"op\":\"call_bridge\",\"method\":\"exchange_buy\"}\n").await.unwrap();
        drop(client);
        serve_request(server, handler).await;
        assert!(completed.load(std::sync::atomic::Ordering::Relaxed));
    }
}
