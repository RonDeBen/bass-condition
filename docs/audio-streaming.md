# Buffered audio transport spike

The native Rust host client and unchanged v1 shared wire contract are documented
in [audio-client.md](audio-client.md). Python remains the diagnostic reference.
Native preparation counted 4,665,278 frames (9,330,556 PCM bytes) for the local
source; this is an offline conversion result, not a hardware playback receipt.
The firmware queue, TCP adapter, DMA geometry and reserve thresholds are unchanged.
Sustained and audible acceptance remain pending; see the current-session gate
below. Earlier no-hardware statements describe the original spike work.

## Current-session software acceptance and hardware blocker

The native host increment passed 8 conversion, 14 loopback and 1 CLI test,
plus 10 core/wire and 10 Python checks, host formatting/Clippy and release build.
The loopback long-input test is not a physical long-run playback measurement.
Receipts now preserve the status before failure cleanup, last observed status,
maximum status-request latency and separate sampled internal/DMA heap minima
in bounded space. Sampled minima are not continuous measurements.

Freshly authorized serial identification, with the board still disconnected
from DAC, amplifier, motors and external power, confirmed ESP32-S3 revision
v0.2 and 16 MB flash. A credential-bearing two-slot S3 audio-only build succeeded.
The subsequent flash command failed. Offline validation with the generated
partition table reported a 1105280-byte image exceeding its 1048576-byte app
partition. This does not establish the board's currently flashed partition layout.

No partition enlargement, erase, successful flash or device network trial occurred.
Reading only the existing 4 KiB partition-table region at 0x8000 was denied:
that additional serial flash-read scope lacked authorization. The user was
unavailable to approve it. Do not retry that denied effect without a later
explicit user request. Preserve the existing layout rather than changing it
speculatively; the board's post-attempt runtime state is unverified.
No monitor or helper process remains running.

**Transport verdict: pending hardware measurements.** This is an audio-only
experiment, not the motion/audio integration plan. No flashing, board reset,
serial access, listening trial, or hardware measurements were performed.
Existing uncommitted controller, hardware, CLI, and documentation work was
preserved. Blink and the standalone 48 kHz tone example are unchanged.

## Implementation

`billy-controller/examples/audio_transport.rs` is a separate ESP32/WROOM example
using the existing ESP-IDF 5.3.2 stack and generated `AudioPins`. It never imports
or initializes the motor controller. The ordinary controller still moves motors
at startup; **do not flash the ordinary controller for this experiment**.

Both ingress adapters use `examples/audio_transport/core.rs`: two or four
fallibly allocated, reusable 8192-byte mono slots, one reservation at a time,
and no whole-clip device allocation. A reservation owns its slot outside the
mutex during network reads. Only a complete validated block is published.
The writer copies up to 256 frames into a 1024-byte stereo scratch buffer,
releases input storage after copying, and performs I2S waits outside the mutex.
Input storage ownership is independent of driver DMA ownership.

The format is signed 16-bit little-endian PCM, **16000 Hz mono**, duplicated
into Philips 16-bit left/right I2S slots. DMA is explicitly **4 x 256 stereo
frames** (4096 sample bytes, excluding descriptors and driver allocations).
Wi-Fi, HTTP tasks, DMA geometry, file, gain and pool geometry stay identical
between transport trials.

Lifecycle: `Idle -> Prefill -> Playing -> Draining -> Complete`. Start is
automatic after the selected pool is full, or the entire shorter file is queued.
Non-final blocks must contain exactly 8192 PCM bytes; this prevents a pool of
tiny blocks from deadlocking prefill. Stop/failure enters `Cleaning` and then
`Stopped`/`Error`. A new begin is required; there is no auto-resume.
Begin is rejected during active playback, cleanup, or an outstanding reservation.

Application starvation and a conservative **32 ms writer scheduling guard**
fail playback. These are software indicators, **not a hardware DMA underrun
counter or a sample-accurate played-frame clock**. I2S auto-clear prevents old
samples from cycling on an empty descriptor. Write calls have a 50 ms deadline
and reject zero progress. IDF semaphore and queue waits and FreeRTOS tick
rounding can extend wall-clock waits; these are bounded API waits, not a
measured hard-real-time guarantee.

Valid total-frame EOF is necessary but insufficient for completion. The writer
appends more than a complete DMA ring of zeros before disabling/destroying the
driver. ESP-IDF's completed-descriptor queue makes those writes a conservative
PCM drain barrier (`esp_driver_i2s/i2s_common.c`, `i2s_channel_write`). Stop/error
destroys the old ring, creates a fresh zero-only ring, flushes zeros and disables
it. Cleanup failure is explicit; silence cannot be guaranteed when hardware or
driver initialization fails. Audible tail, silence and repeated-run behavior
remain hardware acceptance checks.

Wi-Fi power save is read with `esp_wifi_get_ps` after connection, disabled with
`esp_wifi_set_ps(WIFI_PS_NONE)` at begin, and the captured idle policy restored
after drain/cleanup. API failures are reported. Failed restoration blocks
another begin; reset/reinitialize only with hardware approval.

## Protocol and isolation

All multibyte integers are little-endian. Only one playback is active. Experimental
endpoints have **no authentication**: use a trusted isolated LAN, no forwarding,
and no Internet exposure.

| Endpoint | Body / meaning |
| --- | --- |
| `POST :8080/audio/begin` | 16-byte begin body; select HTTP ingress |
| `POST :8080/audio/begin-tcp` | Same begin body; select TCP ingress |
| `GET :8080/audio/status` | State, identity, counters, heap, stacks and actual Wi-Fi PS |
| `POST :8080/audio/stop` | Four-byte playback ID; 202 means stop requested, not finished |
| `POST :8081/audio/chunk` | Eight-byte ID/first-source-frame header followed by PCM |
| TCP `:8082` | Four-byte ID handshake, then length-prefixed blocks |

The begin body is `version:u32=1, rate:u32=16000, channels:u16=1,
bits:u16=16, total_source_frames:u32>0`. Its JSON response supplies a fresh
`playback_id`, `slots`, `block_bytes` and `prefill_frames`.
HTTP blocks are `playback_id:u32, first_source_frame:u32, PCM[2..8192]`.
HTTP requires Content-Length and rejects transfer encoding.

TCP's handshake ID binds the HTTP-negotiated format/length to the connection.
Handshake and block replies are four-byte HTTP-like integer statuses.
Each block is `body_length:u32` followed by the same HTTP block body;
body length must be even and 10..8200. Reads assemble split prefixes, headers,
and payloads. After the accepted final block's acknowledgment, the device closes
the TCP connection; completion is polled over HTTP, not inferred from socket EOF.
Premature disconnect/read failure aborts the identified playback. Stop remains
HTTP control; TCP ingress is interrupted by bounded reads/state validation.

`200` means **queued**, not played. `429` means definitely unaccepted/full and
is the only retryable response. TCP consumes and discards that bounded body
before returning 429, preserving framing. `409` rejects stale IDs, wrong
adapters, gaps/duplicates or busy state; invalid lengths/format return `400`.
I2S/power-policy failures are explicit. A lost acknowledgment, socket timeout,
or ambiguous acceptance is never retried; the sender requests stop and the user
must begin a fresh trial.

Control and uploads use **separate EspHttpServer instances/tasks**. A slow upload
therefore cannot monopolize control. Both HTTP servers, the TCP listener and
TCP worker remain enabled in **both** transport trials. This isolates the
ingress comparison, but does not measure the cost of removing the unused adapter.
The two HTTP stacks are 8192/6144 bytes; TCP and writer stacks are 6144/8192.
Current main stack remains 8000 bytes. Do not add the writer's stack-local
scratch to its stack allocation a second time.

HTTP body reads have a two-second assembly deadline per header/payload and a
500 ms receive wait, in addition to IDF's existing bounded HTTP header/send
waits. TCP uses two-second reads/assembly deadlines and 500 ms sends; a full
block discard also has a total deadline. Missing prefill data fails after five
seconds. These timeout choices and HTTP connection-per-block behavior are part
of this spike's configuration, not a finalized production protocol.

## Build and focused host checks

Run from the repository root using the existing mise/ESP Rust environment:

```sh
mise run check-audio-transport
AUDIO_SLOTS=2 mise run build-audio-transport
AUDIO_SLOTS=4 mise run build-audio-transport
mise exec -- sh -c 'cd billy-controller && env -u RUSTUP_TOOLCHAIN AUDIO_SLOTS=4 cargo clippy --release --example audio_transport --no-default-features -- -D warnings'
mise exec -- rustfmt +stable --edition 2021 --check billy-controller/examples/audio_transport.rs billy-controller/examples/audio_transport/host_tests.rs
mise exec -- llvm-size -A billy-controller/target/xtensa-esp32-espidf/release/examples/audio_transport
```

Results on 2026-11-28: **both release pool configurations built; Clippy and
formatting passed; 9 Rust core/framing tests and 8 Python sender tests passed**.
Tests cover clips larger than either pool, short files, signed mono duplication,
reservation rollback/cancellation, alignment/overflow/order/identity rejection,
full queues, starvation, timeout, repeated playback, fragmented TCP replies,
truncated WAV/HTTP/TCP data, explicit stop and uncertain acknowledgments.
Python fixtures listen only on loopback and shut down/join their servers.
They validate sender behavior, not ESP-IDF networking or real I2S output.

Private Wi-Fi build inputs were unavailable. Credential-free checks retain the
experiment's linked code using opaque credential option values, but **fail before
peripheral setup if booted**. No placeholder credentials were invented. Before
any authorized flash, rebuild with private `WIFI_SSID`/`WIFI_PASSWORD` as described
in the root README. Do not share credential-bearing binaries.

### Actual linked section measurements (credential-free, no default features)

| Configuration | Static DRAM (`data + bss`) | IRAM (`vectors + text + text_end`) | Mapped flash text |
| --- | ---: | ---: | ---: |
| Two-slot spike, both adapters | 36644 bytes | 91511 bytes | 834174 bytes |
| Four-slot spike, both adapters | 36644 bytes | 91511 bytes | 834178 bytes |

These are linker section sizes, **not free RAM**. Pool storage, task stacks,
Wi-Fi/lwIP, sockets and I2S DMA allocate at runtime. Small later code changes or
credential-bearing builds can change sections; rerun `llvm-size` on the exact
trial artifact. No combined runtime heap baseline has been measured.

## Hardware gate and reproducible trials

**Obtain separate explicit approval before any serial connection, identification,
reset, flashing, powering or playback operation.** Verify device identity and
the power arrangement using [hardware safety checks](hardware.md). With power
off, disconnect motor power; verify DAC supply, common signal ground, SCK/FMT/
XSMT and canonical TOML-derived GPIOs. Start amplifier gain at minimum.
Reported tone playback is not proof of power safety or independent stereo wiring.

After approval, set private Wi-Fi inputs and the verified `ESPFLASH_PORT` in the
shell. Build the desired pool configuration first. The following is a **separate
hardware action**, not part of build/check tasks:

```sh
# AUTHORIZED HARDWARE ONLY: replaces firmware and opens a serial monitor.
mise exec -- sh -c 'cd billy-controller && env -u RUSTUP_TOOLCHAIN AUDIO_SLOTS=2 cargo run --release --example audio_transport --no-default-features'
```

For four slots, change only `AUDIO_SLOTS=4`. Never use the ordinary `flash` task.
Exit the monitor with Ctrl+C. No new flash task or automatic device detection
was added.

Prepare a real speech clip longer than the pool on the computer, using an
existing converter if available. For example, **optional** ffmpeg conversion:

```sh
ffmpeg -i speech-source.wav -ac 1 -ar 16000 -c:a pcm_s16le /tmp/speech-16k.wav
```

The sender only accepts preconverted PCM WAV; it does not decode/resample or
load the whole clip. After hardware approval, replace the IP placeholder:

```sh
mise exec -- python3 -B billy-cli/audio_spike.py /tmp/speech-16k.wav --host ESP32_IP --transport http --repeat 5 --report /tmp/http-two.json
mise exec -- python3 -B billy-cli/audio_spike.py /tmp/speech-16k.wav --host ESP32_IP --transport tcp --repeat 5 --report /tmp/tcp-two.json
# Controlled delays: repeat with 100, 250, 500, 750 and 1100 ms.
mise exec -- python3 -B billy-cli/audio_spike.py /tmp/speech-16k.wav --host ESP32_IP --transport http --delay-ms 500 --delay-every 3 --report /tmp/http-delay.json
# Deliberate failures (nonzero sender exit is expected):
mise exec -- python3 -B billy-cli/audio_spike.py /tmp/speech-16k.wav --host ESP32_IP --transport tcp --truncate-after 3 --report /tmp/tcp-truncated.json
mise exec -- python3 -B billy-cli/audio_spike.py /tmp/speech-16k.wav --host ESP32_IP --transport http --stop-after 3 --report /tmp/http-stop.json
```

Run each case with both transports and both permitted pool sizes, alternating
transport order. Delay injection counts blocks starting at one, never delaying
the first block. Follow every failed trial with an explicit clean new run.
Use exactly the same clip and gain (default 0.125, about -18 dB amplitude scaling);
compare its hash in successful reports. Amplifier gain still determines loudness.
Listen to speech early; compare an offline higher-rate reference if necessary,
without claiming this fixed-format spike supports another rate.

The sender polls status after every block identically for both transports and
records payload goodput, ack/gap percentiles, full retries, injected delays,
status latency, final-ack-to-completion time, stop response/terminal latency,
and device status snapshots. Ack timing includes backpressure retries; goodput
includes pacing and status probes, so it is not raw link capacity.

Serial logs mark network-only, pool, both-HTTP-server, TCP listener/task, ready,
I2S and terminal allocation stages. Status reports free/minimum/largest
**internal 8-bit** and **internal DMA-capable** heap values. Those capabilities
overlap: never sum them. Stack watermarks are bytes on this IDF Xtensa port
(`portSTACK_TYPE` is `uint8_t`); zero means not sampled yet for an unused task.
Keep the provisional 32768-byte internal and 8192-byte DMA free reserves
throughout stress trials; firmware checks current headroom at setup and I2S
allocation. Also inspect minima/largest blocks in receipts before accepting
four slots. Do not run the old allocation-exhaustion probe.

## Comparison ledger

**Startup blocker reported on 2026-11-28:** the user flashed a credential-bearing
two-slot example and observed repeated resets immediately after Wi-Fi
`phy_init`, around 800 ms after boot. The network baseline, pool allocation,
transport-ready stage and playback were not reached. Further audio trials and
pool-size changes are paused; identical reset cycles add no useful evidence.

The reported ELF SHA-256 prefix `37141c7af` matches the local pre-diagnostic
artifact (`37141c7af9e27acb037f42f15b960d83423af0da7b287d32c33e22e4413ec354`).
The board log shows a v6.1 espflash bootloader and a v5.3.2-dirty application;
the locally generated bootloader is v5.3.2-dirty. Espflash 4.7 uses a bundled
bootloader unless an explicit bootloader path is supplied. This explains the
version difference, **not the reset cause**. Generated SDK configuration still
uses a 2 MiB flash setting while the flashed bootloader reports 4 MiB; do not
change partitions or erase NVS as a speculative fix.

Generated release settings enable panic printing/reboot, brownout detection,
stack canaries and an 8000-byte main stack. No panic/backtrace/returned error
was captured. ROM `SW_RESET` is not a decoded diagnosis: IDF can use a software
reset after a brownout interrupt while preserving an IDF reset-reason hint.
The first reset excerpt alone did not distinguish power/RF initialization,
stack pressure or other startup faults.

Prepared startup diagnostics log IDF's decoded `esp_reset_reason`, before/after
Wi-Fi startup stages, internal/DMA heap and the main stack watermark. Returned
startup errors are logged explicitly and halt in an idle loop instead of
automatically retrying. No pool or transport configuration was changed.
**Diagnostic capture, 2026-11-28:** the user reported
`IDF reset_reason=9 (brownout=9, panic=4, software=3)`. Wi-Fi driver creation
and configuration completed; the reset followed
`Startup before Wi-Fi start / PHY initialization` and `phy_init`.
Immediately before Wi-Fi start, internal 8-bit heap had 224944 free bytes,
110592 largest-block bytes and a 223140-byte lifetime minimum. Internal DMA
heap had 224048 free bytes. The main stack watermark was 4732 bytes.
These are pre-audio startup snapshots, not simultaneous streaming budgets.

This confirms **brownout**, without identifying the electrical cause.
Inspect the USB source/cable, carrier regulation and connected loads before
planning a separately approved isolated-power test. Do not disable brownout
protection, erase NVS, change pool sizes or send audio. Establish stable startup
before comparing transports or changing the flashed bootloader.

**Isolated-board result, 2026-11-28:** the user removed all external ESP32
wiring and kept DAC/amplifier and motor power off, retaining the existing dock
and approximately two-foot USB-A-to-C cable. The diagnostic still reported
`reset_reason=9` and reset at Wi-Fi/PHY startup, before the network baseline.
Removing the external connections did not resolve the failure. The dock,
USB cable/connectors and the carrier's power regulation remain untested
possibilities; this does not identify which one causes the voltage dip.
Another identical trial on that same USB path adds little evidence. The next
useful comparison requires a different known-good USB power/data path, while
keeping the board isolated and the firmware unchanged.

**Direct-USB result, 2026-11-28:** with the board still isolated, the user
switched to USB-C-to-C directly from the laptop and recovered monitor output
on the verified CP2102 serial port. The initial boot reported power-on
(`reset_reason=1`); the following boot reported brownout (`reset_reason=9`).
Both stopped at Wi-Fi/PHY initialization, without reaching the network
baseline. Bypassing the dock did not resolve the brownout. USB source/cable
quality and the board's power circuitry are not distinguished by these logs.
No firmware, pool, bootloader or NVS changes are justified by this result alone.

| Transport / pool | Input capacity (not guaranteed reserve) | Release build | Runtime heap / stacks | Goodput / gap / stop / drain | Speech / starvation / recovery |
| --- | --- | --- | --- | --- | --- |
| HTTP / two slots | 16384 bytes, 512 ms | Pass | Pending | Pending | Pending |
| TCP / two slots | 16384 bytes, 512 ms | Pass | Pending | Pending | Pending |
| HTTP / four slots | 32768 bytes, 1024 ms | Pass | Pending | Pending | Pending |
| TCP / four slots | 32768 bytes, 1024 ms | Pass | Pending | Pending | Pending |

At 16 kHz input consumes 32000 bytes/s and stereo I2S consumes 64000 bytes/s.
Each full block lasts 256 ms. Use observed `queued_frames`, reserve minima and
occupancy rather than treating nominal capacity as guaranteed stall protection.
EOF drain is excluded from minimum application reserve. More slots do not
repair insufficient average goodput; TCP does not eliminate radio stalls.

HTTP reuses EspHttpServer but pays a request/session per block and a second
server for isolated control. TCP adds a listener, a 6144-byte worker stack,
socket state and bounded framing/discard/ack cleanup. Both are already in the
same linked artifact and add **no dependencies**; their isolated linker/code
cost and active socket heap deltas have not been measured. Report task/server
allocation deltas and active-connection deltas, not estimates as results.

**Recommendation remains pending.** Prefer HTTP if the observed envelope meets
requirements with comparable simplicity; choose TCP only if same-configuration
measurements show a meaningful robustness, latency, memory or maintenance gain.
Still outstanding: actual runtime heap/stack headroom, on-device HTTP/TCP
short-read behavior, Wi-Fi policy restoration, listening quality, stop/status
response under load, output drain/silence and repeated-run recovery. No measured
latency or stall envelope is available from host tests. No listeners were left
running, no dependencies installed, no commits made, and no hardware accessed.
Repository-wide `git diff --check` still reports pre-existing trailing whitespace
in `src/main.rs`, `src/websocket_server.rs` and `shared-models/src/lib.rs`; those
unrelated edits were left intact.

## ESP32-S3 isolated-board trials, 2026-11-29

These results supersede the hardware-pending status above **only for the S3
trials described here**. The preceding classic-ESP32 measurements and brownout
history remain separate. Board identification confirmed ESP32-S3 revision v0.2
and 16 MB flash. PSRAM was not enabled. Motor, DAC and amplifier wiring remained
disconnected; no audible output or speech quality was evaluated.

The standalone tone example completed all I2S stages. Credential-bearing
`audio_transport` builds using `hardware-esp32s3.toml` reached Wi-Fi connection
and transport readiness for both pool sizes. No brownout was observed.
Streaming used the same generated four-second, 440 Hz PCM WAV: 64000 signed
16-bit mono frames at 16000 Hz, sender gain 0.125, longer than either pool.
The existing 9 Rust and 8 Python host checks also passed.

| Trial | Two slots | Four slots |
| --- | --- | --- |
| Five baseline runs per transport | HTTP 5/5, TCP 5/5 complete | HTTP 5/5, TCP 5/5 complete |
| 100 / 250 ms delay every third block | Both transports complete | Both transports complete |
| 500 ms delay every third block | Both report `Starved`; clean recovery succeeds | Both complete |
| 750 ms delay every third block | Both report `Starved`; clean recovery succeeds | Both report `Starved`; clean recovery succeeds |
| 1100 ms delay every third block | Both report `Starved`; clean recovery succeeds | TCP reports `I2s` under memory pressure; remaining cases paused |
| Stop / truncated block, followed by clean playback | Both terminate and recover | Paused after memory-pressure failure |

Successful runs submitted all 64000 frames, reported no software starvation or
I2S errors, and restored Wi-Fi power-save policy to its captured value of 1.
Two-slot stop/cleanup terminal observations were approximately 88-223 ms across
the induced failures. Truncation trials also request explicit stop, so HTTP's
`Stopped` result does not independently prove receiver-only truncation cleanup.
These are software/API observations, not audible silence or DMA-underrun proof.

Repeated connections reduced free heap substantially. After the two-slot
baseline, internal free heap recovered from about 149 KB to 220 KB over a
130-second idle observation, consistent with transient connection storage;
this is not proof against every leak. The sustained four-slot run later reached
a 22220-byte internal lifetime minimum, below the provisional 32768-byte
reserve, and reported the coarse I2S-stage error `I2s` before submitting frames.
Control initially still responded, but subsequent 2-second and 5-second
connection attempts timed out. No detailed serial failure log was recovered:
the precise I2S failure and later loss of responsiveness are not diagnosed.
Four-slot stress acceptance therefore **failed**, despite passing baselines.

Trials stopped on that unexpected error. Two-slot firmware was rebuilt and
reflashed; the control endpoint subsequently reported `Idle`, no error, and
220876 internal / 212452 DMA-capable free bytes. All host serial monitors were
closed. Raw trial receipts and the generated WAV remain in the local Copilot
session artifacts, not tracked files; credential-bearing binaries stay private.

Transport choice remains pending. Delay results describe this short clip,
pacing and LAN, not a general maximum stall guarantee. Two-slot baselines were
run HTTP first then TCP; four-slot baselines alternated order. Longer-run memory
and control robustness, four-slot recovery/failure cases, receiver-only
truncation, and actual speech/listening acceptance remain outstanding.
