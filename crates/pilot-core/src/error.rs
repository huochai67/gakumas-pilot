use pilot_protocol::ExecutionBoundary;
use thiserror::Error;

pub type PilotResult<T> = Result<T, PilotError>;

#[derive(Debug, Error)]
pub enum PilotError {
    #[error("bridge disconnected: {0}")]
    BridgeDisconnected(String),

    #[error("bridge timeout ({execution:?}) on `{method}`: {message}")]
    BridgeTimeout {
        method: String,
        execution: ExecutionBoundary,
        message: String,
    },

    #[error("bridge error [{code}] ({execution:?}): {message}")]
    BridgeRemote {
        code: String,
        execution: ExecutionBoundary,
        message: String,
    },

    #[error("safety guard blocked `{method}`: {reason}")]
    SafetyBlocked { method: String, reason: String },

    #[error("human handoff required ({kind}): {reason}")]
    HandoffRequired { kind: String, reason: String },

    #[error("operation cancelled")]
    Cancelled,

    #[error("master pack error: {0}")]
    Master(String),

    #[error("solver error: {0}")]
    Solver(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("{0}")]
    Other(String),
}

impl PilotError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::BridgeDisconnected(_) => "BRIDGE_DISCONNECTED",
            Self::BridgeTimeout {
                execution: ExecutionBoundary::Dispatched,
                ..
            } => "EXECUTION_UNKNOWN",
            Self::BridgeTimeout { .. } => "GAME_TIMEOUT",
            Self::BridgeRemote { .. } => "BRIDGE_ERROR",
            Self::SafetyBlocked { .. } => "SAFETY_BLOCKED",
            Self::HandoffRequired { .. } => "HANDOFF_REQUIRED",
            Self::Cancelled => "CANCELLED",
            Self::Master(_) => "MASTER_ERROR",
            Self::Solver(_) => "SOLVER_ERROR",
            Self::Io(_) => "IO_ERROR",
            Self::Json(_) => "JSON_ERROR",
            Self::Other(_) => "INTERNAL_ERROR",
        }
    }
}
