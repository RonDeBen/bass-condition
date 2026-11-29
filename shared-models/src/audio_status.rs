//! JSON observations, separate from the firmware queue state and binary codec.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Idle,
    Prefill,
    Playing,
    Draining,
    Cleaning,
    Complete,
    Stopped,
    Error,
}

impl State {
    pub fn terminal(self) -> bool {
        matches!(self, Self::Complete | Self::Stopped | Self::Error)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Begin {
    pub playback_id: u32,
    pub block_bytes: usize,
    pub slots: u32,
    pub prefill_frames: u32,
    pub transport: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Heap {
    pub free: u64,
    pub minimum: u64,
    pub largest: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memory {
    #[serde(rename = "internal_8bit")]
    pub internal: Heap,
    #[serde(rename = "internal_dma")]
    pub dma: Heap,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub playback_id: u32,
    pub state: State,
    pub transport: String,
    pub error: Option<String>,
    pub total_frames: u32,
    pub received_frames: u32,
    pub submitted_frames: u32,
    pub queued_frames: u32,
    pub underruns: u32,
    pub i2s_errors: u32,
    pub wifi_ps: Option<u32>,
    pub wifi_ps_read_error: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Memory>,
}

#[derive(Debug, Deserialize)]
pub struct Queued {
    pub queued: bool,
}

#[derive(Debug, Deserialize)]
pub struct Stop {
    pub stop_requested: bool,
}
