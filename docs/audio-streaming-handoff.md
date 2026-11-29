# Handoff: real-song playback and bounded streaming

## Native-host software increment

The approved audio-only software increment now exists in `billy-client` and the
Rust package beside the Python scripts in `billy-cli`. See
[audio-client.md](audio-client.md) for public API, exact v1 fixtures, conversion
rules, blocking lifecycle, software socket-ownership evidence and remaining gates.
Offline preparation counted 4,665,278 frames / 9,330,556 PCM bytes; no source or
converted music was uploaded, persisted as a fixture or committed.
The lower-frequency status cadence is provisional, not hardware-tuned.
Integrated software checks passed. With fresh approval and the board still
isolated, serial identification confirmed ESP32-S3 revision v0.2, 16 MB flash.
The audio-only flash command failed; offline image validation found the
1105280-byte image cannot fit the generated 1048576-byte application partition.
No successful flash or running-firmware state was verified.
Reading only the existing partition table to preserve its layout was denied,
and the user was unavailable to authorize that additional scope. Do not retry
the flash read or change partitions without fresh explicit approval. No device
networking or audible acceptance occurred; the post-attempt board state remains
unverified. No serial monitor or other helper remains running.
Historical recommendations below remain context; native Rust no longer needs
an external converter for MP3/standard integer PCM WAV preparation.

## Objective and user direction

Move from isolated transport diagnostics to the actual experience of streaming
a locally supplied, legally obtained copy of "Don't Worry, Be Happy" through
Billy Bass. Keep decoding, conversion and pacing on the computer; keep the
controller a bounded playback endpoint.

The user wants to explore a common controller/sender protocol and a sender
that adapts to device capacity, potentially using `429` responses with an
estimated retry delay. These are design directions, not an approved protocol
or a request to immediately create a separate repository.

Start with a brief proposal grounded in the existing code and measurements.
Then implement the smallest agreed increment. Do not introduce motor
synchronization, codecs on the ESP32, or a new production transport in this
phase.

## Verified starting point

Hardware: ESP32-S3 revision v0.2, 16 MB flash, advertised N16R8 board. The
current profile selects S3 GPIOs/target but does not enable PSRAM or establish
an 8 MB usable allocation budget. ESP-IDF is v5.3.2.

During the 2026-11-29 trials, the board was isolated: DAC, amplifier, motor
wiring and external power disconnected. The standalone I2S tone sequence
completed. Wi-Fi/transport startup succeeded, unlike the classic ESP32's
confirmed brownout at PHY initialization. No S3 brownout was observed;
this does not establish safety or stability with additional loads connected.

The same generated four-second 440 Hz clip was used throughout: 64000 frames
of signed 16-bit little-endian mono PCM at 16000 Hz, sender gain 0.125.

| Observation | Two slots | Four slots |
| --- | --- | --- |
| Baseline completion | HTTP 5/5 and TCP 5/5 | HTTP 5/5 and TCP 5/5 |
| Delays every third block completed by both | 100 / 250 ms | 100 / 250 / 500 ms |
| Larger delay behavior | 500 / 750 / 1100 ms: explicit starvation, then successful clean recovery | 750 ms: starvation, then successful clean recovery |
| Stop / truncated upload, then new playback | Both transports terminate and recover | Not completed before stress failure |
| Sustained stress | Transient heap decline recovered after idle in one observation | Unexpected I2S-stage error, followed by control connection timeouts |

Successful streams submitted exactly 64000 frames, reported no software
starvation or I2S errors, and restored the captured Wi-Fi power-save policy.
Two-slot internal free heap recovered from about 149 KB to 220 KB after
130 seconds idle. This is consistent with transient connection storage,
not definitive proof of its cause or absence of other leaks.

Under sustained four-slot traffic, internal heap reached a 22220-byte lifetime
minimum, below the provisional 32768-byte reserve. The next TCP delay trial
reported `I2s` before submitting any frames. That error covers the I2S stage,
including its headroom check; the exact failing operation was not captured.
Control initially responded, then timed out. Do not describe this as a
diagnosed DMA bug, proven leak, or brownout.

Tests stopped. Two-slot firmware was rebuilt/reflashed; last verified status
was `Idle`, no error, with about 220 KB internal and 212 KB DMA-capable free.
No host monitor remains running. Audible playback has not been tested.
Raw receipts are in the previous local Copilot session artifacts; they are
not a repository dependency. The durable measurement ledger is
[`audio-streaming.md`](audio-streaming.md#esp32-s3-isolated-board-trials-2026-11-29).

## Read these first

| File | Purpose |
| --- | --- |
| `docs/audio-streaming.md` | Protocol, invariants, build commands and measurement history |
| `billy-controller/examples/audio_transport.rs` | Wi-Fi, HTTP/TCP ingress, status, writer and cleanup |
| `billy-controller/examples/audio_transport/core.rs` | Bounded pool, reservation ownership and lifecycle |
| `billy-controller/examples/audio_transport/wire.rs` | Rust wire parsing |
| `billy-controller/examples/audio_transport/host_tests.rs` | Core/framing checks |
| `billy-cli/audio_spike.py`, `billy-cli/test_audio_spike.py` | Python sender and checks |
| `shared-models/src/lib.rs`, `shared-models/Cargo.toml` | Existing Rust shared-models crate, currently focused on commands/movements |
| `hardware-esp32s3.toml`, `docs/hardware-esp32s3.md`, `docs/hardware.md` | Selected GPIOs and power/wiring restrictions |
| `mise.toml`, `tools/firmware.py`, `README.md` | Environment and board-aware build selection |

The worktree contains substantial existing uncommitted work, including the
other agent's S3 support. Preserve it. Historical general project-status
documents are not authoritative about whether this audio spike exists.

## Recommended order

### 1. Establish bounded long-run behavior

Do this before attempting a full song. Four-second success does not establish
multi-minute playback. Both adapters currently remain active in both trials,
and the sender opens/closes HTTP connections for each status request and each
HTTP block. Even TCP playback polls status after every block.

Investigate actual socket lifetime, closure ownership, TIME_WAIT/resource
retention, allocation sizes, polling frequency, and the control timeout.
These are investigation targets, not established root causes. Compare memory
minima and largest blocks during playback and after cooldown. Keep internal
and DMA-capable heap measurements separate; their capabilities overlap.

Evaluate persistent connections and lower-frequency status sampling only
after understanding the current response helper: it forces `Connection: close`
and schedules socket closure, including for requests with unread bodies.
Do not merely remove that safeguard. Reuse requires correct request/body
consumption and error-session handling on both ends.

Keep the two-slot baseline and current protection thresholds initially.
Make the I2S-stage failure more diagnostic if needed. Do not suppress the
error, lower reserves, disable brownout protection, or enable bigger buffers
as a substitute for finding the problem.

### 2. Define a shared wire contract, not just shared language types

There is already a Rust `shared-models` crate; prefer evolving an in-repository
contract before extracting a new repository. The sender is Python, so a Rust
crate alone cannot prevent wire drift.

Define explicit versioning, byte order, lengths, units, states, identity,
acknowledgment/error semantics and control/status fields. Use language-neutral
documentation plus shared golden byte/JSON fixtures and Rust/Python conformance
tests. Generate bindings only if the benefit justifies the tooling. Keep
device-facing encoding bounded; no base64 or whole-clip device allocation.

Separate the external protocol from the controller's internal queue state and
host-specific file/conversion types. If independent release cycles later
justify a common repository, extract the already tested contract with an
explicit compatibility/versioning policy.

### 3. Add advisory backpressure and bounded sender pacing

Current behavior already includes `429` for definitely unaccepted/full blocks.
The sender retries only that response, sleeping 10 ms, with a five-second
deadline. A `200` acknowledges queued data, not played data.

Explore a response containing `accepted: false`, playback identity,
`retry_after_ms`, and meaningful capacity/queue fields. A delay estimate should
describe when storage for the next admissible block may become available, not
simply total queued audio duration. Slot release happens after copying to the
writer scratch buffer, before physical playback completes. A reservation or
cleanup may also make capacity unavailable.

Treat the hint as advisory: clamp unreasonable values, enforce deadlines, and
keep acceptance authoritative. No extra threads, unbounded upload window,
or sleeping while holding the firmware's queue mutex. Preserve rapid initial
prefill; delaying before the required pool is full can prevent playback start.
The existing non-final blocks must be exactly 8192 PCM bytes.

HTTP `Retry-After` integer seconds are coarse for subsecond audio buffering.
If using it, define how it relates to a millisecond body hint without turning
a short backpressure event into a one-second starvation-producing wait.
TCP currently replies with a four-byte numeric status, so adding structured
capacity/hints requires explicit framing/version negotiation, not an
unannounced extension.

Do not automatically resend after lost acknowledgments or ambiguous timeouts.
Keep explicit stop and fresh playback identity unless separately designing
and testing idempotent duplicate acknowledgments. Reject stale IDs, wrong
transport, gaps and duplicates. Status is not a sample-accurate playback clock.

### 4. Try the song, first briefly and then end to end

Ask the user for a local source file; do not obtain, embed or commit the song,
lyrics, converted audio, or copyrighted fixtures. Use an installed host
converter if available. The current sender accepts only preconverted PCM WAV:

```sh
# LOCAL_SOURCE and PCM_WAV are user-supplied local paths outside tracked files.
ffmpeg -i "$LOCAL_SOURCE" -ac 1 -ar 16000 -c:a pcm_s16le "$PCM_WAV"
```

Start with a short excerpt after the memory/control checks, then a complete
song and repeated playback. The computer reads/transmits incrementally; the
board holds only the reusable pool. At this format, ingress consumes
32000 bytes/s; one 8192-byte block represents 256 ms. Network goodput must
exceed consumption over time, with enough buffer for observed stalls.

Be explicit that 16 kHz mono is the existing speech-oriented baseline, not
music-fidelity acceptance. I2S duplicates mono into left/right slots. Higher
rate or true stereo is a separate format/throughput/DMA-budget change; do not
silently add it while comparing transports or fixing memory behavior.

## Hardware and secrets gate

Obtain fresh explicit hardware approval in the new session before serial
access, reset, flashing or playback. Confirm current wiring and device identity;
the last observed isolated state is not permission to assume today's setup.

Before audible playback, verify the final selected profile and physical DAC
wiring while unpowered. Current proposed S3 audio GPIOs are BCK 18, LRCK 17,
DIN 9. Check DAC VIN, common signal ground, SCK/FMT/XSMT and amplifier wiring
against the hardware docs. Keep motor power disconnected and amplifier gain
at minimum. Do not flash the ordinary controller: it moves motors at startup.

Private `WIFI_SSID`, `WIFI_PASSWORD`, `ESPFLASH_PORT` and `HARDWARE_CONFIG` are
provided by the Git-ignored root `mise.local.toml`. Use `mise run`/`mise exec`;
check presence rather than printing contents. Do not commit local settings,
ports, network addresses, credentials, or credential-bearing binaries. Sanitize
serial output before exposing it in tool results; logs can contain the SSID.
Use only a trusted isolated LAN; experimental endpoints are unauthenticated.

## Validation and deliverables

Use the existing focused checks:

```sh
mise run check-audio-transport
HARDWARE_CONFIG=hardware-esp32s3.toml AUDIO_SLOTS=2 mise run build-audio-transport
```

Run applicable existing formatting/Clippy checks for code changes using the
board-aware environment; old direct Cargo commands may target classic ESP32.
Build/check tasks do not authorize hardware access.

Deliver the agreed wire contract, any narrowly scoped memory/pacing changes,
cross-language conformance and focused behavior tests, and updated trial
receipts/ledger. Verify sustained heap/control responsiveness, safe failure
and clean restart, exact frame accounting, Wi-Fi policy restoration, and
audible start/tail/silence with the user. Distinguish measured results from
software counters and hypotheses. Do not choose HTTP versus TCP based on
four-second baselines alone.

Suggested fresh-agent kickoff:

> Read `docs/audio-streaming-handoff.md` and the canonical files it references.
> Help turn the current S3 audio-only spike into reliable long-song streaming.
> First propose a narrow plan for the observed memory/control failure and a
> shared Rust/Python wire contract with advisory backpressure. Preserve existing
> work, do not access hardware without fresh approval, and keep credentials and
> the user's music local.
