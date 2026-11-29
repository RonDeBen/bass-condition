use serde::{Deserialize, Serialize};
pub mod audio_status;
pub mod audio_wire;

/// JSON-based command format (current, but memory-hungry)
#[derive(Debug, Serialize, Deserialize)]
pub struct BillyBassCommand {
    /// Base64 encoded audio data
    pub audio: String,

    /// Audio format (e.g., "wav")
    pub audio_format: String,

    /// Simple sequence of mouth movements
    pub mouth_movements: Vec<MouthMovement>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MouthMovement {
    /// Time offset from audio start (ms)
    pub start_time_ms: u32,

    /// Direction (true = opening, false = closing)
    pub is_opening: bool,

    /// Speed (0-255)
    pub speed: u8,

    /// Duration to hold this movement (ms)
    pub duration_ms: u32,
}

/// Compact binary protocol for memory-constrained streaming
///
/// Format Philosophy:
/// - No audio data in command (streamed separately or referenced by URL/ID)
/// - Fixed-size records for predictable memory usage
/// - Small enough to fit many movements in a single packet
pub mod compact {
    use super::MouthMovement;

    /// Compact movement chunk - fits 10 movements in ~100 bytes
    /// Compare to JSON which would be 500-1000 bytes for the same data
    #[derive(Debug, Clone)]
    pub struct CompactMovementChunk {
        pub chunk_id: u16,                    // Which chunk is this (for ordering)
        pub total_chunks: u16,                // Total chunks in sequence
        pub movements: [CompactMovement; 10], // Fixed array
        pub valid_count: u8,                  // How many movements are actually used (0-10)
    }

    /// Single movement - 10 bytes instead of ~50-100 bytes in JSON
    #[repr(C, packed)]
    #[derive(Debug, Clone, Copy)]
    pub struct CompactMovement {
        pub start_time_ms: u32, // 4 bytes: 0 to 4.2 million ms (~71 minutes)
        pub duration_ms: u16,   // 2 bytes: 0 to 65535 ms (~65 seconds)
        pub speed: u8,          // 1 byte: 0-255
        pub is_opening: u8,     // 1 byte: 0=closing, 1=opening (could pack with speed)
        pub _padding: [u8; 2],  // 2 bytes: reserved for future use
    }

    impl From<&MouthMovement> for CompactMovement {
        fn from(m: &MouthMovement) -> Self {
            CompactMovement {
                start_time_ms: m.start_time_ms,
                duration_ms: m.duration_ms.min(65535) as u16,
                speed: m.speed,
                is_opening: if m.is_opening { 1 } else { 0 },
                _padding: [0; 2],
            }
        }
    }

    impl From<CompactMovement> for MouthMovement {
        fn from(c: CompactMovement) -> Self {
            MouthMovement {
                start_time_ms: c.start_time_ms,
                duration_ms: c.duration_ms as u32,
                speed: c.speed,
                is_opening: c.is_opening != 0,
            }
        }
    }

    impl CompactMovementChunk {
        pub const BYTE_LEN: usize = 6 + 10 * 10;

        /// Create a new chunk from a slice of movements
        pub fn from_movements(
            movements: &[MouthMovement],
            chunk_id: u16,
            total_chunks: u16,
        ) -> Self {
            let mut compact_movements = [CompactMovement {
                start_time_ms: 0,
                duration_ms: 0,
                speed: 0,
                is_opening: 0,
                _padding: [0; 2],
            }; 10];

            let valid_count = movements.len().min(10);
            for (i, movement) in movements.iter().take(10).enumerate() {
                compact_movements[i] = CompactMovement::from(movement);
            }

            CompactMovementChunk {
                chunk_id,
                total_chunks,
                movements: compact_movements,
                valid_count: valid_count as u8,
            }
        }

        /// Serialize to bytes (106 bytes total)
        pub fn to_bytes(&self) -> Vec<u8> {
            let mut bytes = Vec::with_capacity(Self::BYTE_LEN);

            bytes.extend_from_slice(&self.chunk_id.to_le_bytes());
            bytes.extend_from_slice(&self.total_chunks.to_le_bytes());
            bytes.push(self.valid_count);
            bytes.push(0); // padding

            for movement in &self.movements {
                bytes.extend_from_slice(&movement.start_time_ms.to_le_bytes());
                bytes.extend_from_slice(&movement.duration_ms.to_le_bytes());
                bytes.push(movement.speed);
                bytes.push(movement.is_opening);
                bytes.extend_from_slice(&movement._padding);
            }

            bytes
        }

        /// Deserialize from bytes
        pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
            if bytes.len() != Self::BYTE_LEN || bytes[4] > 10 {
                return None;
            }

            let chunk_id = u16::from_le_bytes([bytes[0], bytes[1]]);
            let total_chunks = u16::from_le_bytes([bytes[2], bytes[3]]);
            let valid_count = bytes[4];

            let mut movements = [CompactMovement {
                start_time_ms: 0,
                duration_ms: 0,
                speed: 0,
                is_opening: 0,
                _padding: [0; 2],
            }; 10];

            let mut offset = 6;
            for movement in &mut movements {
                *movement = CompactMovement {
                    start_time_ms: u32::from_le_bytes([
                        bytes[offset],
                        bytes[offset + 1],
                        bytes[offset + 2],
                        bytes[offset + 3],
                    ]),
                    duration_ms: u16::from_le_bytes([bytes[offset + 4], bytes[offset + 5]]),
                    speed: bytes[offset + 6],
                    is_opening: bytes[offset + 7],
                    _padding: [bytes[offset + 8], bytes[offset + 9]],
                };
                offset += 10;
            }

            Some(CompactMovementChunk {
                chunk_id,
                total_chunks,
                movements,
                valid_count,
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn chunks_round_trip_with_empty_partial_and_full_movement_arrays() {
            for count in [0, 1, 10] {
                let movements: Vec<_> = (0..count)
                    .map(|i| MouthMovement {
                        start_time_ms: i * 100,
                        duration_ms: 250,
                        speed: 200,
                        is_opening: i % 2 == 0,
                    })
                    .collect();
                let bytes = CompactMovementChunk::from_movements(&movements, 2, 3).to_bytes();
                assert_eq!(bytes.len(), CompactMovementChunk::BYTE_LEN);
                let decoded = CompactMovementChunk::from_bytes(&bytes).unwrap();
                assert_eq!((decoded.chunk_id, decoded.total_chunks), (2, 3));
                assert_eq!(decoded.valid_count as usize, movements.len());
                for (actual, expected) in decoded.movements.iter().zip(&movements) {
                    let actual = MouthMovement::from(*actual);
                    assert_eq!(actual.start_time_ms, expected.start_time_ms);
                    assert_eq!(actual.duration_ms, expected.duration_ms);
                    assert_eq!(actual.speed, expected.speed);
                    assert_eq!(actual.is_opening, expected.is_opening);
                }
            }
        }

        #[test]
        fn rejects_movement_counts_outside_the_fixed_array() {
            let mut bytes = CompactMovementChunk::from_movements(&[], 0, 1).to_bytes();
            for count in [11, 255] {
                bytes[4] = count;
                assert!(CompactMovementChunk::from_bytes(&bytes).is_none());
            }
        }

        #[test]
        fn rejects_truncated_and_oversized_chunks() {
            let mut bytes = CompactMovementChunk::from_movements(&[], 0, 1).to_bytes();
            for length in 0..bytes.len() {
                assert!(CompactMovementChunk::from_bytes(&bytes[..length]).is_none());
            }
            bytes.push(0);
            assert!(CompactMovementChunk::from_bytes(&bytes).is_none());
        }
    }
}

/// Memory usage comparison helper
pub fn compare_formats() {
    println!("\n📊 Format Comparison:");
    println!("════════════════════════════════════════");

    // Example: 50 movements for a 5-second clip
    let movement_count: usize = 50;

    // JSON format (approximate)
    let json_per_movement = 80; // Rough estimate with formatting
    let json_total = movement_count * json_per_movement;
    let json_with_audio = json_total + 10_000; // 10KB audio base64 encoded

    // Compact format
    let compact_chunks = movement_count.div_ceil(10);
    let compact_total = compact_chunks * compact::CompactMovementChunk::BYTE_LEN;

    println!("For {} movements:", movement_count);
    println!("  JSON (movements only):  ~{} bytes", json_total);
    println!("  JSON (with 7.5KB audio): ~{} bytes", json_with_audio);
    println!("  Compact binary:          {} bytes", compact_total);
    println!(
        "  Space saved:            ~{}%",
        ((json_total - compact_total) * 100) / json_total
    );
    println!("════════════════════════════════════════\n");
}
