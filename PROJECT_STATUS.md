# Billy Bass Project Status

## 🎯 Project Vision

Billy Bass as a **"Music Visualizer Display Device"** - A simple endpoint that:
- Receives commands over HTTP
- Moves motors (mouth, head, tail)
- Plays audio through speakers
- Has minimal intelligence - just execution

The **"Intelligence Layer"** lives elsewhere:
- Laptop/server with lots of RAM and CPU
- Can run ML models, audio processing, TTS
- Sends compact commands to Billy Bass
- Examples: ChatGPT TTS, music player, live mic input

## ✅ What's Working

### Motor Control (Excellent)
- ✅ Smooth PWM control for mouth and head
- ✅ Direction change protection (prevents motor damage)
- ✅ Ramping for smooth starts/stops
- ✅ Speech syllable support
- ✅ Comprehensive test suite

**Files:**
- `billy-controller/src/billy/mod.rs` - Core motor control
- `billy-controller/src/billy/mouth.rs` - Mouth movements
- `billy-controller/src/billy/billy_bass_tests.rs` - Test patterns

### Web Server (Working)
- ✅ HTTP server on ESP32
- ✅ WiFi connectivity
- ✅ JSON command endpoint
- ✅ Basic HTML interface

**Files:**
- `billy-controller/src/websocket_server.rs` - HTTP API
- `billy-controller/src/main.rs` - Application entry

## 🔴 Known Issues

### 1. Speakers Not Implemented
**Status:** No audio playback code exists yet

**What needs to be done:**
- Add I2S audio output driver
- Buffer management for streaming
- Audio format support (WAV, MP3, etc)
- Sync audio playback with motor movements

**ESP32 I2S Notes:**
- I2S0 and I2S1 available
- Can output to DAC or external I2S amplifier
- Typical setup: 16kHz-48kHz, 16-bit mono/stereo
- DMA buffer size: 512-2048 bytes typical

### 2. Memory Constraints
**Status:** Major concern for streaming audio + movements

**The Problem:**
- ESP32 has ~100-200KB usable RAM
- JSON format is verbose (80+ bytes per movement)
- Base64 audio wastes 33% more space
- Can't fit even 5 seconds of audio in one message

**Example:**
```
5 seconds at 16kHz mono 16-bit = 160KB raw audio
Base64 encoded = 213KB
+ JSON overhead + movements = 215-220KB
Result: Too big for ESP32 RAM!
```

## 🆕 What We Just Added

### 1. Memory Profiling Tools

**New file:** `billy-controller/src/memory_utils.rs`

Functions:
- `MemoryInfo::current()` - Get current RAM usage
- `test_allocation_limits()` - Test max allocatable memory

Usage in code:
```rust
let mem = MemoryInfo::current();
mem.log();  // Prints nice formatted memory status
```

### 2. Diagnostic Endpoints

**Modified file:** `billy-controller/src/websocket_server.rs`

New endpoints:
- `GET /memory` - Returns JSON with current memory status
- `POST /test-payload` - Test arbitrary payload sizes

Example:
```bash
curl http://192.168.1.100:8080/memory
# Returns: {"free_bytes":156432,"largest_block":110592,"used_percentage":48.9}

curl -X POST http://192.168.1.100:8080/test-payload --data-binary @testfile.bin
# Returns memory usage info
```

### 3. Compact Binary Protocol

**Modified file:** `shared-models/src/lib.rs`

New format that's **87% smaller than JSON**:

**Comparison:**
```
50 movements:
  JSON:    ~4,000 bytes
  Compact:   530 bytes  (87% smaller!)

100 movements:
  JSON:    ~8,000 bytes
  Compact: 1,060 bytes  (87% smaller!)
```

**Format details:**
- Fixed 106-byte chunks
- Each chunk = 10 movements
- No audio data in chunks (streamed separately)
- Binary format (no parsing overhead)

**New endpoint:** `POST /command-compact`

### 4. Python CLI Client

**New directory:** `billy-cli/`

A complete Python client that demonstrates the "intelligence layer" concept:

**Features:**
- Check memory status
- Test payload sizes
- Send animations (JSON or binary)
- Generate test patterns (talk, sing, test)
- Compare format sizes

**Usage:**
```bash
# Check memory
python billy_client.py --host 192.168.1.100 memory

# Test payload size
python billy_client.py --host 192.168.1.100 test-payload --size 10240

# Send test animation (JSON)
python billy_client.py --host 192.168.1.100 animate --pattern test

# Send talking animation (compact binary)
python billy_client.py --host 192.168.1.100 animate --pattern talk --duration 5 --compact

# Compare formats
python billy_client.py compare-formats
```

## 📋 Recommended Next Steps

### Phase 1: Understand the Constraints (Do This First!)
1. **Flash and test the new code** on your ESP32
2. **Run memory tests:**
   ```bash
   python billy_client.py --host <IP> memory
   python billy_client.py --host <IP> test-payload --size 1024
   python billy_client.py --host <IP> test-payload --size 10240
   python billy_client.py --host <IP> test-payload --size 51200
   ```
3. **Test both formats:**
   ```bash
   # JSON format
   python billy_client.py --host <IP> animate --pattern talk --duration 3
   
   # Compact format
   python billy_client.py --host <IP> animate --pattern talk --duration 3 --compact
   ```
4. **Document your findings:**
   - How much RAM is actually free after WiFi/HTTP?
   - What's the largest single payload that works?
   - Does the compact format save memory in practice?

### Phase 2: Add Audio Playback
1. **Choose audio output method:**
   - Option A: Internal DAC - simple but lower quality; its pins are currently
     assigned to motors in the [canonical hardware map](docs/hardware.md#canonical-esp32-pin-inventory-and-firmware-assignments)
   - Option B: I2S to external amp (MAX98357A, etc) - better quality
   - Option C: I2S DAC (PCM5102, etc) - best quality

2. **Implement basic audio playback:**
   - I2S driver setup
   - DMA buffer management (512-2048 bytes)
   - Play from memory buffer

3. **Test audio + movements together:**
   - Sync timing
   - Memory usage with both running

### Phase 3: Streaming Architecture
Based on Phase 1 findings, implement one of these:

#### Option A: Small Audio Chunks (If RAM > 50KB available)
```
Client sends:
1. Movement list (compact format, <1KB)
2. Audio in 4KB chunks
3. Billy Bass plays audio, executes movements

Pros: Simple, one-way communication
Cons: Requires ~50KB RAM buffer
```

#### Option B: URL-based Audio (If RAM < 50KB)
```
Client sends:
1. Movement list (compact format)
2. Audio URL (HTTP stream)
3. Billy Bass streams audio, executes movements

Pros: Minimal RAM usage
Cons: Requires network during playback, more complex
```

#### Option C: Hybrid Chunked Streaming
```
Client sends:
1. First movement chunk + first audio chunk
2. Billy Bass starts playback
3. Client streams remaining chunks while playing
4. Double buffering keeps it smooth

Pros: Minimal RAM, can handle long clips
Cons: Most complex, requires timing coordination
```

### Phase 4: Intelligence Layer Enhancements

Enhance `billy_client.py` with:

1. **Audio Processing:**
   ```python
   # Analyze audio file for mouth movements
   python billy_client.py process-audio song.mp3 --sync-method amplitude
   ```

2. **TTS Integration:**
   ```python
   # Use ChatGPT TTS
   python billy_client.py tts "Hello, I'm Billy Bass!" --provider openai
   ```

3. **Live Audio:**
   ```python
   # Real-time microphone visualization
   python billy_client.py live-mic --device 0
   ```

4. **Music Visualizer:**
   ```python
   # Sync to beat/amplitude
   python billy_client.py visualize song.mp3 --mode beat
   ```

## 🔧 Technical Details

### ESP32 Memory Layout (Typical)
- Total RAM: ~300KB
- WiFi/BT stack: ~50-80KB
- HTTP server: ~20-40KB
- Your code: ~20-30KB
- **Available for data: ~100-150KB**

### I2S Audio Setup (Future)
Standalone audio diagnostics use the selected hardware TOML; controller audio
integration is still future work. Keep classic assignments in
[`hardware.toml`](hardware.toml) and replacement-board assignments in
[`hardware-esp32s3.toml`](hardware-esp32s3.toml); see the
[board-selection instructions](README.md#select-the-board) and
[S3 pinout](docs/hardware-esp32s3.md). Physical wiring remains unverified.

```rust
// Typical I2S config for ESP32
I2S: I2S0
Sample rate: 16000 Hz (speech) or 44100 Hz (music)
Bits: 16-bit
Channels: 1 (mono) or 2 (stereo)
DMA buffer: 1024 bytes * 2 buffers
```

### Compact Binary Protocol Details
```
Chunk Structure (106 bytes):
  Header (6 bytes):
    - chunk_id: u16 (2 bytes)
    - total_chunks: u16 (2 bytes)
    - valid_count: u8 (1 byte)
    - padding: u8 (1 byte)
  
  Movements (100 bytes = 10 * 10 bytes):
    Each movement (10 bytes):
      - start_time_ms: u32 (4 bytes)
      - duration_ms: u16 (2 bytes)
      - speed: u8 (1 byte)
      - is_opening: u8 (1 byte)
      - padding: u16 (2 bytes)
```

## 📁 File Structure

```
bass-condition/
├── billy-controller/          # ESP32 firmware
│   ├── src/
│   │   ├── main.rs           # Entry point, WiFi setup
│   │   ├── websocket_server.rs  # HTTP API
│   │   ├── memory_utils.rs   # NEW: Memory profiling
│   │   └── billy/
│   │       ├── mod.rs        # Motor control
│   │       ├── mouth.rs      # Mouth movements
│   │       └── billy_bass_tests.rs  # Test patterns
│   └── Cargo.toml
│
├── shared-models/             # Data structures shared between firmware and client
│   ├── src/
│   │   └── lib.rs            # UPDATED: Added compact binary format
│   └── Cargo.toml
│
├── billy-cli/                 # NEW: Python client (intelligence layer)
│   ├── billy_client.py       # Main client script
│   ├── requirements.txt      # Dependencies
│   └── README.md             # Client documentation
│
└── PROJECT_STATUS.md          # This file
```

## 🎬 Quick Start

### 1. Test Current Functionality (No ESP32 needed)
```bash
cd billy-cli
pip install -r requirements.txt
python billy_client.py compare-formats
```

### 2. Build and Flash (ESP32 required)
```bash
cd billy-controller
export WIFI_SSID="YourWiFi"
export WIFI_PASSWORD="YourPassword"
cargo build --release
cargo espflash flash --release --monitor
```

### 3. Test with Hardware
```bash
# Note the IP address from the ESP32 serial output
# Then from billy-cli:
python billy_client.py --host <ESP32_IP> memory
python billy_client.py --host <ESP32_IP> animate --pattern test
```

## 🤔 Questions to Answer

Before implementing audio:

1. **What audio quality do you need?**
   - Speech only (16kHz mono) → ~32KB per second
   - Music (44.1kHz stereo) → ~176KB per second

2. **What's the typical use case?**
   - Short phrases (< 5 seconds) → Can buffer in RAM
   - Long speeches/songs → Need streaming
   - Live audio → Need real-time processing

3. **What's your audio source?**
   - Pre-recorded files → Can optimize offline
   - TTS API → Generate on demand
   - Live microphone → Real-time processing

4. **How many movements per second?**
   - Speech: ~10 movements/second
   - Music visualization: ~30-60 movements/second

## 📚 Resources

### ESP32 Audio
- [ESP-IDF I2S Documentation](https://docs.espressif.com/projects/esp-idf/en/latest/esp32/api-reference/peripherals/i2s.html)
- [esp-idf-svc I2S examples](https://github.com/esp-rs/esp-idf-svc/tree/master/examples)

### Audio Processing (Python)
- `pydub` - Audio file manipulation
- `librosa` - Audio analysis (amplitude, beat detection)
- `sounddevice` - Real-time audio I/O

### Mouth Sync Algorithms
- **Amplitude-based:** Open/close based on volume
- **Phoneme-based:** Map speech sounds to mouth shapes
- **ML-based:** Use models like Wav2Lip or SyncNet

---

**Created:** 2025-11-05
**Status:** Ready for Phase 1 testing

