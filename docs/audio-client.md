# Native host audio client and audio v1 contract

This is an audio-only implementation alongside the Python transport spike,
not a replacement for motion tools. Firmware TCP/core behavior, two-slot
8192-byte geometry, I2S DMA and reserve protections are unchanged.
**Software checks do not satisfy sustained or audible hardware acceptance.**

## Public Rust boundary

`billy-client` and `billy-cli` are independent host Cargo packages with path
dependencies; there is no root workspace or ESP-IDF toolchain selection.

```rust,no_run
use billy_client::{Client, ConnectionConfig, PreparedAudio, PrepareOptions,
    PlaybackOptions, CancellationToken};
use std::time::Duration;

// Prepare locally before any network request.
let audio = PreparedAudio::from_path("local-media/source.mp3", PrepareOptions::default())?;
// Supply approved explicit SocketAddr values; constructing Client does no I/O.
let client = Client::new(ConnectionConfig { control, upload,
    request_timeout: Duration::from_secs(2) })?;
let cancel = CancellationToken::default(); // clone to caller-owned worker/controller
let summary = client.play(&audio, &PlaybackOptions::default(), &cancel, |_| {})?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

The complete compilable worker example is `billy-client/examples/play.rs`.
An embedding program can cancel using a cloned token without installing signals.
The library never prints, parses arguments, exits, spawns networking threads,
retries entire playback or exposes speculative transport plugins.

- `PreparedAudio::from_pcm(Vec<u8>)` takes ownership of already prepared PCM;
  gain is not reapplied. `pcm()`, `frames()`, `duration()`, `chunks()` are read-only.
  Chunk items expose `first_frame` and borrowed `pcm`; HTTP streams a small
  header chained to the borrowed slice, with Content-Length, not chunked uploads.
- `from_path(path, PrepareOptions { gain })` prepares native MP3/integer PCM WAV.
  `excerpt(start..end)` copies only a checked output-frame region.
- `Client::play(&audio, &options, &token, callback)` owns lifecycle and cleanup.
  Callbacks receive `Progress::{Began,Queued,Status,Complete}` and must be short,
  nonblocking and nonpanicking. Queued/submitted counts are not a physical clock.
- `status()` returns typed `Status`; `stop(id, cleanup_timeout)` requests stop
  only for that identity and waits for terminal cleanup. No implicit discovery.
- `PlaybackSummary` includes exact frame totals, final typed status and bounded
  `Metrics` (control/upload/status request counts, full rejections, accepted
  blocks/frames, maximum acknowledgment gap, maximum status-request latency and
  elapsed time). Metrics retain the last decoded status and per-field sampled
  heap minima in constant space; these are not continuous heap measurements.
  `ClientError` preserves primary `Failure`, known ID, the last status before
  cleanup, optional cleanup failure and aggregate metrics. Unknown/lost begin
  identity is explicitly uncertain:
  the client never guesses an ID or stops a playback found by status afterward.

Cancellation is cooperative between operations and in retry waits (10 ms checks).
It does not interrupt a socket operation or preparation. Requests default to two
seconds; full retries have a five-second deadline and 10 ms wait. Only a valid
429 `accepted:false` reply permits resubmission; timeouts, redirects, lost,
oversized or malformed acknowledgment bodies never permit a resend. Proxy
discovery, redirects and pooling are disabled. Each request closes its connection,
matching the firmware safeguard for rejected/unread upload bodies.

Begin validates fresh identity, fixed block geometry, prefill and empty initial
state. Initial prefill is rapid. Normal status observation occurs by elapsed
time (one-second provisional interval) after prefill, not per block. Diagnostic
reference mode samples each post-prefill block. Drain polls every 20 ms, bounded
by prepared duration plus five seconds. Complete requires matching identity,
exact received/submitted totals, zero queued frames, no software starvation/I2S
error and restored captured Wi-Fi policy. Failure/cancellation requests known-ID
stop and observes cleanup within three seconds. Cleanup failures remain visible;
historical I2S errors are conservatively not treated as proof of silence.

## Native preparation

Symphonia **0.5.5** (MPL-2.0, dependency MSRV 1.53), with only MP3/WAV/PCM
features, decodes packetwise. Rubato **0.16.2** (MIT, dependency MSRV 1.61)
uses the verified `FftFixedIn<f64>` bandlimited FFT/antialiasing API, fixed
2048-frame mono input and reusable output buffers. These exact releases were
chosen for their compatible inspected APIs; newer major APIs are not assumed.
Ureq **2.12.1** (MIT/Apache-2.0) handles private blocking HTTP; CLI-only Clap
**4.5.53** and Ctrlc **3.5.1** own arguments/signals. Host MSRV is **1.88**,
accounting for resolved encoding_rs/ICU transitives and `as_chunks`; validation
used stable **1.100.1**, not an installed 1.88 toolchain. Host lockfiles preserve
the tested resolutions. Existing shared-models MSRV remains 1.77.

Stereo downmix is `(L+R)/2`; no normalization/replay gain. Finite gain 0..=1
(default 0.125) precedes signed i16 quantization: multiply normalized samples
by 32768, ties-to-even round, saturate to -32768..32767. This agrees with the
Python signed 16-bit baseline, including positive/negative half ties.

MP3 frame boundaries and WAV lengths/alignment/rates are checked before probing;
truncated/malformed inputs are not silently skipped. Standard PCM WAV is
supported; extensible/float/compressed WAV, multichannel and free-format MP3
are rejected. MP3 delay/padding trimming is applied once by Symphonia for
Xing/Info metadata; untagged MP3 disables duration-estimate-based gapless
trimming. Invalid Xing trim arithmetic is rejected before decoder probing.
Without encoder trim metadata, MP3 cannot invent missing gapless information.

Only final mono PCM plus packet/decoder/resampler working buffers is retained,
not the full decoded stereo source. The resampler's reported output delay is
discarded; final partial input is zero padded and delayed real samples are
flushed through reusable buffers. Zero-padding-only output is discarded.
Retained output count is **ceil(actual decoded source frames * 16000 / source
rate)**: every output sample whose start time is inside the decoded source
extent. This is not MP3 duration metadata and includes no artificial delay/tail.
Counts are checked against u32 and reliable container totals. Non-final chunks
are 4096 frames/8192 bytes; final chunks are nonempty and even-sized.
Host PCM growth/excerpts use fallible allocation; small dependency-owned decoder/
FFT allocations still follow Rust's allocator-abort policy on system-wide OOM.

Synthetic tests generate PCM WAV, MPEG null-granule silence and optional
gapless metadata; no recorded music is used as a fixture. Tests cover gain,
stereo, impulse alignment/tail, partial-block counts, anti-aliasing, malformed/
truncated input, frame overflow and borrowed chunk boundaries.

## Audio v1 contract

The dependency-free codec is `shared-models/src/audio_wire.rs`; serde status
observations are separate in `audio_status.rs`. Firmware maps codec validation
to existing `core::Error` without changing core ownership or TCP framing.

All multibyte numbers are little-endian:

| Request | Exact bytes/meaning |
|---|---|
| HTTP begin (`/audio/begin`) or TCP-control begin (`/audio/begin-tcp`) | 16 bytes: version u32=1, rate u32=16000, channels u16=1, bits u16=16, nonzero total_source_frames u32 |
| HTTP chunk (`/audio/chunk`) | ID u32, first_source_frame u32, signed i16 LE mono PCM[2..8192] |
| HTTP stop (`/audio/stop`) | ID u32, exactly 4 bytes |
| Existing TCP handshake | ID u32 then numeric status u32 |
| Existing TCP block | body_length u32 (even, 10..8200), same chunk body, numeric status u32 |

Identity is fresh per begin; offsets and total count mono source frames, not
bytes or stereo I2S frames. All non-final chunks must be full-size. There is
one outstanding ordered block. Begin JSON contains `playback_id`, `block_bytes`,
`slots`, `prefill_frames`, `transport:"Http"` (or existing `"Tcp"`).
HTTP 200 chunk body is `{"queued":true}` and means **queued**, not played.
HTTP 202 stop body is `{"stop_requested":true}`, not finished cleanup.
429 rejection is definitely unaccepted/full with `accepted:false`; only this
permits retry. 400 rejects format/length; 409 rejects identity/order/busy/transport.
Other errors are explicit and not retried. TCP full responses retain numeric
429, consume/discard a bounded body, and preserve existing framing. TCP EOF
after final acknowledgment is not completion; HTTP status remains authoritative.

States: Idle, Prefill, Playing, Draining, Cleaning, Complete, Stopped, Error.
Status supplies identity/transport/error, total/received/submitted/queued source
frames, underruns and I2S errors, actual Wi-Fi PS/read error. Additional firmware
diagnostics remain compatible unknown JSON fields; optional heap observations
are `memory.internal_8bit` and `memory.internal_dma`, each containing free,
minimum, largest bytes. Capabilities overlap; never sum them.

`fixtures/audio-v1/*.hex` are language-neutral exact wire bytes for five synthetic
signed frames (-32768,-1,0,1,32767), ID 7, offset 0; JSON files cover begin,
queued, stop and Complete. Rust firmware host tests and Python contract tests
consume the same golden data; host tests deserialize the typed JSON observations.
These examples are test receipts, not measured hardware values.

## Software validation and remaining gate

Focused commands:

```sh
mise run check-audio-client
mise run check-audio-transport
HARDWARE_CONFIG=hardware-esp32s3.toml AUDIO_SLOTS=2 mise exec -- sh -c \
  'cd billy-controller && env -u WIFI_SSID -u WIFI_PASSWORD python3 ../tools/firmware.py build --release --example audio_transport --no-default-features'
```

Pinned socket ownership was inspected locally: esp-idf-svc 0.51.0 configures
`close_fn:None` (`src/http/server.rs:159`), wraps `httpd_req_recv` at 1069,
sends chunked replies at 1085 and terminates them at 1123. ESP-IDF v5.3.2
`httpd_main.c:51` accepts sockets; `httpd_sess.c:189` initializes reusable
session records, `:475-489` queues close work, and `:354-386` closes the socket,
clears contexts and frees the session slot. `httpd_queue_work` (`httpd_main.c:145`)
can fail sending its control message; blocking behavior is configuration-dependent.
Firmware `response` continues to force close and check/log scheduling errors.
`httpd_txrx.c:301-385` implements chunked responses with scratch-buffer header
bounds. Firmware rejection bodies are bounded strings; host reads at most 8193
bytes to enforce an 8192-byte JSON ceiling, including errors and chunked replies.

This proves intended ownership, **not** lwIP retention timing, reserve safety or
absence of leaks. Earlier connection retention explanations remain hypotheses.
No reserve, DMA, I2S behavior, HTTP keep-alive or TCP changes were made; no new
I2S-stage instrumentation is justified without another measured failing stage.

Loopback tests use finite two-slot acceptance/backpressure, checksum/count only
for a generated 292-second input, fresh repeats, delayed drain, identity/order,
429 deadline, uncertain/oversized/redirected/chunked acknowledgments,
status/accounting/policy failure, cancellation and cleanup failure/deadline.
Listeners bind loopback and terminate/join. They do not reproduce actual I2S
timing, ESP-IDF heap or a 292-second physical trial.

Local native preparation of the supplied music produced **4,665,278 frames,
9,330,556 PCM bytes, 291.579875 seconds**, counted from decoded output. Only
metadata was reported; source and output audio were not copied into fixtures,
uploaded, persisted as converted media or committed.

Sustained generated playback, heap/control/cooldown receipts, status-cadence
comparison, song excerpt/full/repeats, truncated-upload receiver recovery,
and user audible start/tail/silence all remain **hardware-only acceptance gaps**.
Fresh approval and verified unpowered wiring/device identity are required first.
The current session's approved flash attempt did not succeed: the image exceeds
the generated 1 MiB application partition. An additional read of the board's
existing partition layout was denied and remains unauthorized; no partition
changes or device network trials were performed. See the current-session gate
in [audio-streaming.md](audio-streaming.md).
