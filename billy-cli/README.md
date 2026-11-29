# Billy Bass Client

## Native audio-only Rust CLI

The new Rust package sits beside the unchanged Python diagnostics. It uses
`billy-client` for all preparation and playback policy. No ESP toolchain or
external converter is needed; host Rust MSRV is 1.88 (checks used stable 1.100.1).

```sh
# Repository root; LOCAL_SOURCE remains local, never committed.
cargo +stable run --release --manifest-path billy-cli/Cargo.toml -- prepare "$LOCAL_SOURCE"
mise run check-audio-client
mise run build-audio-client
```

`prepare` is offline and prints only the exact prepared frame/byte count and
format. MP3 and standard integer PCM WAV (8/16/24/32-bit, mono/stereo,
8000..192000 Hz) are supported. WAV extensible/compressed/float formats and
free-format MP3 are rejected. All output is signed 16-bit LE 16000 Hz mono.
Stereo is averaged; default amplitude gain is 0.125. The entire prepared
mono PCM stays in host memory, not in the device.

The following commands contact hardware and require separate explicit approval:

```sh
# HOST_IP must be an explicit IP literal, not a URL/hostname.
billy-cli/target/release/billy-cli status --host "$HOST_IP"
billy-cli/target/release/billy-cli play "$LOCAL_SOURCE" --host "$HOST_IP" \
  --gain 0.125 --repeat 2 --report local-audio-reports/trial.json
billy-cli/target/release/billy-cli stop --host "$HOST_IP" --playback-id "$PLAYBACK_ID"
```

Create `local-audio-reports/` yourself if needed; report files must not already
exist. Reports omit input paths and network endpoints and stream one bounded
receipt per repeat. Preparation failures occur before a trial/report is opened.
`play` prepares once, repeats with fresh identities only after verified completion,
and stops on the first failure. `--start-frame` and `--frames` select a checked
output-frame excerpt (16000 frames/second). `--control-port`, `--upload-port`,
`--request-timeout-ms` override explicit connection configuration.
`--status-per-block` selects reference diagnostic sampling after prefill; normal
sampling is elapsed-time based at one second. Final drain is sampled at 20 ms.
These cadences are provisional, not a measured long-song hardware guarantee.
Ctrl+C requests cooperative cancellation; an in-flight request can take up to
its deadline, followed by bounded identity-scoped cleanup. Failure/cancellation
or inability to persist a report exits nonzero. Stop waits for terminal cleanup;
a stop acknowledgment or upload acknowledgment alone is not completion/silence.

See [audio v1 contract and library API](../docs/audio-client.md). TCP, motion,
live sources, async and transport plugins are not part of this Rust increment.
Use a trusted isolated LAN; these firmware endpoints are unauthenticated.

## Existing Python motion/diagnostic client

This is the "intelligence layer" for Billy Bass. Billy Bass itself is just a simple web server that accepts commands and moves motors. This client does all the smart stuff: generating animations, processing audio, etc.

## Architecture

```
┌─────────────────────┐
│  Billy Bass Client  │ ← You are here
│  (This script)      │ ← Does: Smart processing, audio analysis, TTS
│                     │ ← Has: Lots of RAM, CPU, can run ML models
└──────────┬──────────┘
           │ HTTP API (JSON or Binary)
           ▼
┌─────────────────────┐
│    Billy Bass       │
│    (ESP32 + Fish)   │ ← Does: Motor control, play audio
│                     │ ← Has: ~100KB RAM, limited CPU
└─────────────────────┘
```

## Installation

```bash
pip install requests
```

## Usage

### Check Memory Status

See how much RAM is available on Billy Bass:

```bash
python billy_client.py --host 192.168.1.100 memory
```

### Test Payload Sizes

Test what size payloads Billy Bass can handle:

```bash
# Test 1KB
python billy_client.py --host 192.168.1.100 test-payload --size 1024

# Test 10KB
python billy_client.py --host 192.168.1.100 test-payload --size 10240

# Test 50KB
python billy_client.py --host 192.168.1.100 test-payload --size 51200
```

### Send Animations

#### Simple test pattern (JSON format):
```bash
python billy_client.py --host 192.168.1.100 animate --pattern test
```

#### Talking animation for 3 seconds (JSON format):
```bash
python billy_client.py --host 192.168.1.100 animate --pattern talk --duration 3
```

#### Singing animation for 5 seconds (Compact binary format):
```bash
python billy_client.py --host 192.168.1.100 animate --pattern sing --duration 5 --compact
```

### Compare Formats

See the memory savings of compact binary vs JSON:

```bash
python billy_client.py compare-formats
```

## Format Comparison

### JSON Format (Current)
- **Pros:** Human readable, easy to debug, widely supported
- **Cons:** Verbose (80+ bytes per movement), requires JSON parsing
- **Typical size:** ~4KB for 50 movements

### Compact Binary Format (New)
- **Pros:** 87% smaller, predictable size, no parsing overhead
- **Cons:** Not human readable, requires chunking for many movements
- **Typical size:** 530 bytes for 50 movements (106 bytes per chunk of 10 movements)

## Next Steps

### Add Audio Processing
Process audio files and extract mouth sync data:
- Analyze amplitude envelope
- Detect syllables/phonemes
- Generate movement timings

### Add Speech Synthesis Integration
Connect to TTS services:
- OpenAI TTS
- Google TTS
- Local TTS engines

### Add Real-time Audio Visualization
Stream audio from microphone and generate real-time movements.

### Add Music Visualization
Analyze music and create synchronized movements (like a VU meter with a fish mouth).

