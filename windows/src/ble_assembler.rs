use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CHUNK_TTL: Duration = Duration::from_secs(10);

#[derive(Hash, PartialEq, Eq)]
struct BufferKey {
    peer_id: String,
    seq: u16,
}

struct BufferState {
    total_chunks: usize,
    chunks: HashMap<usize, Vec<u8>>,
    updated_at: Instant,
}

/// Reassembles BLE GATT frames formatted as `[msg_seq:2 BE][chunk_idx:1][chunk_cnt:1][payload...]`.
pub struct BleChunkAssembler {
    buffers: Mutex<HashMap<BufferKey, BufferState>>,
}

impl BleChunkAssembler {
    pub fn new() -> Self {
        Self {
            buffers: Mutex::new(HashMap::new()),
        }
    }

    pub fn append(&self, peer_id: &str, frame: &[u8]) -> Option<Vec<u8>> {
        if frame.len() < 5 {
            return None;
        }
        let seq = u16::from_be_bytes([frame[0], frame[1]]);
        let chunk_idx = frame[2] as usize;
        let chunk_cnt = frame[3] as usize;
        if chunk_cnt == 0 || chunk_idx >= chunk_cnt {
            return None;
        }

        let payload = frame[4..].to_vec();
        let now = Instant::now();

        let mut guard = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, state| now.duration_since(state.updated_at) <= CHUNK_TTL);

        if chunk_cnt == 1 {
            return Some(payload);
        }

        let key = BufferKey {
            peer_id: peer_id.to_string(),
            seq,
        };
        let state = guard.entry(key).or_insert_with(|| BufferState {
            total_chunks: chunk_cnt,
            chunks: HashMap::with_capacity(chunk_cnt),
            updated_at: now,
        });
        if state.total_chunks != chunk_cnt {
            state.total_chunks = chunk_cnt;
            state.chunks.clear();
        }
        state.chunks.insert(chunk_idx, payload);
        state.updated_at = now;

        if state.chunks.len() < state.total_chunks {
            return None;
        }

        let finished = guard.remove(&BufferKey {
            peer_id: peer_id.to_string(),
            seq,
        })?;

        let mut combined = Vec::new();
        for idx in 0..finished.total_chunks {
            combined.extend_from_slice(finished.chunks.get(&idx)?);
        }
        Some(combined)
    }
}
