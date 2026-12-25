//! Wire protocol, domain snapshots, and control-socket contracts for `gakumas-pilot`.
//!
//! All messages between `GakumasPilotBridge.dll` and `pilot-core` travel over a single
//! full-duplex localhost TCP connection encoded as NDJSON (one UTF-8 JSON object per line).

pub mod control;
pub mod snapshot;
pub mod wire;

pub use control::{
    ContestRivalDto, ContestStageDto, ContestStateDto, ControlRequest, ControlResponse,
    RunStatusDto,
};
pub use snapshot::{
    AccountSnapshot, ActionOutcome, CapsuleEntry, CapsuleSnapshot, ClubSnapshot, DailySnapshot,
    ExamSessionSummary, ExamSnapshot, FindMatch, GameSnapshot, GiftItem, LayoutNode, MissionItem,
    ObservationSource, ProduceSnapshot, PvpRival, PvpSnapshot, ScreenshotResult, ShopItem,
    SupportCardItem, WorkStatus,
};
pub use wire::{
    BridgeEvent, BridgeEventKind, BridgeHello, ExecutionBoundary, RequestMessage, ResponseError,
    ResponseMessage, WireMessage, PROTOCOL_VERSION,
};
