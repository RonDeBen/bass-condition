# Bass Condition

ESP32 firmware and host tools for controlling a Big Mouth Billy Bass.

## Toolchain setup (macOS)

The firmware supports **classic ESP32 / WROOM32** and the replacement
**ESP32-S3 dual USB-C N16R8** board, using Rust with ESP-IDF **v5.3.2**, as configured in
[`billy-controller/.cargo/config.toml`](billy-controller/.cargo/config.toml).
These instructions are not for ESP32-C3/C6 boards. Arduino IDE, PlatformIO,
and a separate manual ESP-IDF installation are not needed.

Install Apple's Command Line Tools if `xcode-select -p` fails:

```sh
xcode-select --install
```

Install [Rust via rustup](https://rustup.rs/) and
[mise](https://mise.jdx.dev/getting-started.html) if they are not already
available. On macOS, mise can be installed with `brew install mise`.
Run these commands from the repository root, **not** from `billy-controller`,
whose toolchain override requires `esp` to exist already:

```sh
mise trust mise.toml
mise install
mise run setup
```

[`mise.toml`](mise.toml) pins Python, CMake, Ninja, and the Rust CLI helpers.
Rust itself is **not managed by mise**: `espup` installs the named `esp`
toolchain, and [`billy-controller/rust-toolchain.toml`](billy-controller/rust-toolchain.toml)
selects it through Cargo/rustup. Firmware tasks clear `RUSTUP_TOOLCHAIN` for
the Cargo process so an inherited toolchain does not override that file.
Rust library dependencies remain in the Cargo manifests.

Setup generates an ignored `.mise/export-esp.sh`; mise imports its exported
variables for every task. No version-specific paths need to be added to Fish
or Bash configuration. `mise run` and `mise exec` work without shell activation,
so agents can use the same commands as an interactive terminal.

Setup installs support for both ESP32 and ESP32-S3. Rerun `mise run setup` if
the existing toolchain was installed for classic ESP32 only.

Python 3.11 is pinned to avoid Apple's older Python 3.9.6, which can fail to
discover metadata for installed ESP-IDF dependencies. ESP-IDF chooses its
Python environment based on the `python3` on `PATH`. The first firmware build
downloads ESP-IDF and its native compiler/Python dependencies into the ignored
`billy-controller/.embuild/` directory, so allow extra time and disk space.

List the documented tasks with `mise tasks`. To run another command with the
project's tools and environment, use `mise exec -- <command>`.

## Select the board

The replacement board is the [ESP32-S3 dual Type-C N16R8 from Amazon
B0CKXJLP4B](https://www.amazon.com/dp/B0CKXJLP4B), advertised with 16 MB flash
and 8 MB PSRAM. Its [supplied pinout and wiring reference](docs/hardware-esp32s3.md)
are kept separately from the old board.

Select it in the ignored `mise.local.toml` at the repository root (merge into
its existing `[env]` table if present):

```toml
[env]
HARDWARE_CONFIG = "hardware-esp32s3.toml"
# ESPFLASH_PORT = "/dev/cu.YOUR_ACTUAL_BOARD_PORT"
```

To switch back, set `HARDWARE_CONFIG = "hardware.toml"`. With no selection,
the classic ESP32 remains the default; existing wiring is not silently remapped.
For a temporary shell selection use
`export HARDWARE_CONFIG=hardware-esp32s3.toml` in Bash or
`set -gx HARDWARE_CONFIG hardware-esp32s3.toml` in Fish.

All mise firmware build/flash tasks use `tools/firmware.py` to derive `MCU`
and the matching `xtensa-esp32-espidf` or `xtensa-esp32s3-espidf` Cargo target
from the selected TOML. Paths are relative to the repository root (absolute
paths also work). Invalid profiles fail instead of falling back.
Selecting N16R8 does not enable PSRAM or expand flash partitions; see the
[memory caveat](docs/hardware-esp32s3.md#selection-and-first-connection).

## Connect the ESP32 over USB

The [reported development board](docs/hardware.md#esp32-and-orientation-reference)
has a USB-C connector; the [replacement S3 board](docs/hardware-esp32s3.md)
has two. For S3, identify the **USB-to-UART** connector by physical labels
for the initial console test, rather than guessing its left/right position.
Use a **data-capable USB-A-to-USB-C or USB-C-to-USB-C
cable** matching your computer/adapter. A charge-only cable can light the power
LED but cannot flash firmware. Some inexpensive USB-C boards do not work with
C-to-C cables; try an A-to-C data cable in that case.

For the initial test, disconnect motor/audio wiring and external power while
the board is unpowered, then power **only the isolated ESP32 board via USB**.
Do not connect external supplies and USB together until the board's power
arrangement is verified.

Find the board's serial port:

```sh
mise run ports
```

Compare the list with the board unplugged and plugged in; do not assume an
existing `usbmodem` port belongs to the ESP32. Set the actual new port and
identify the chip (this resets the board, but does not flash it):

```sh
export ESPFLASH_PORT="/dev/cu.usbserial-REPLACE_WITH_YOUR_PORT"
mise run board-info
```

In Fish, use `set -gx ESPFLASH_PORT /dev/cu.usbserial-REPLACE_WITH_YOUR_PORT`
instead of `export`. The port is machine-specific; do not put it in the shared
`mise.toml`. If you want to persist just the port locally, the ignored
`mise.local.toml` can contain an `[env]` table with `ESPFLASH_PORT`.

If no new port appears, try another known-good data cable, USB port, or a direct
connection instead of a dock. If the USB bridge appears but no serial port does,
identify its chip before installing a driver: common bridges are
[Silicon Labs CP210x](https://www.silabs.com/developer-tools/usb-to-uart-bridge-vcp-drivers)
and [WCH CH340/CH341](https://www.wch-ic.com/downloads/CH341SER_MAC_ZIP.html).
Do not install arbitrary drivers or flash unrelated serial devices.

If the serial port exists but flashing stalls at connection, hold **BOOT**,
press and release **EN/RESET**, start the flash command, and release BOOT once
the tool connects. Close other serial monitors first.

## First test: blink (no Wi-Fi or fish wiring)

[`billy-controller/examples/blink.rs`](billy-controller/examples/blink.rs)
toggles GPIO2 every 500 ms and prints each transition. GPIO2 is a **diagnostic
assumption**, not a verified LED assignment for this carrier; many classic
ESP32 boards wire a blue user LED there. A red power LED normally stays on and
cannot be controlled by firmware. Keep GPIO2 free of external wiring.
On the S3 board, GPIO2 has no LED shown; use serial logs for this diagnostic.
Its GPIO48 RGB LED needs an addressable-LED protocol and will not blink with
this example.

From the repository root, after setting up the toolchain:

```sh
mise run build-blink
# Once ESPFLASH_PORT identifies the ESP32:
mise run flash-blink
```

The blink tasks pass `--no-default-features` to exclude Embassy. When invoking
Cargo directly, use the wrapper from the repository root:
`mise exec -- python3 tools/firmware.py build --release --example blink --no-default-features`.
The controller retains Embassy through the default `embassy` feature and is
Cargo's default run target.

Only the `flash`, `flash-blink`, and `flash-audio` tasks flash firmware. They use Cargo's
configured `espflash flash --monitor` runner and replace the existing firmware.
Expect the user LED to blink once per second and the serial monitor to print
`GPIO2 high` / `GPIO2 low`. Exit the monitor with Ctrl+C. If messages appear but
no LED blinks, flashing worked; verify the board's user LED wiring rather than
trying random GPIOs.

## Second test: PCM5102 stereo audio (no Wi-Fi or motors)

The owner reports blink working. The next diagnostic is
[`billy-controller/examples/audio.rs`](billy-controller/examples/audio.rs),
which uses the generated `AudioPins` from the selected hardware TOML, not a separate pin
map. Follow the [audio wiring and power checks](docs/hardware.md#selected-audio-test-connections)
**before powering the DAC**. Its line-level output goes to the amplifier, not
directly to the speakers. Disconnect motor power for this test.

From the repository root:

```sh
mise run build-audio
# After wiring/power checks, with ESPFLASH_PORT set to the ESP32:
mise run flash-audio
```

Flashing replaces blink; no Wi-Fi credentials are needed. Start with the
amplifier volume at minimum and raise it cautiously. Low digital levels do
not guarantee quiet speakers when amplifier gain is high.

After five seconds of silence, the serial monitor labels each stage: a
left-only 440 Hz tone, a right-only 660 Hz tone, a both-channel 200-2000 Hz
pitch sweep, then both-channel 440 Hz tones at approximately -36, -30, -24,
and -18 dBFS (about 1.6%, 3.1%, 6.3%, and 12.5% of full-scale amplitude).
Tones have 50 ms fades and one-second silent gaps. The test runs once and
stays silent; press EN/RESET to repeat. This checks channel assignment,
obvious distortion/rattles, and relative loudness, not calibrated acoustic
volume or the speakers' full frequency response.

If silent, check DAC power, common GND, SCK tied low, FMT low (I2S),
XSMT high (unmuted), and the amplifier's input/power/volume. Read the
module's jumper labels rather than assuming a numbered jumper layout.
If left and right are reversed, trace the amplifier/speaker channel wiring
rather than swapping BCK and LRCK. Audio playback is not yet hardware-verified.

## Build and run the controller

**Existing build limitation:** the default Embassy feature currently fails
to link with `undefined reference to __pender` on both board targets.
Blink/audio diagnostics omit that feature and are unaffected; selecting the
S3 profile does not resolve this independent controller issue.

Only reconnect the fish after completing the
[hardware safety checks](docs/hardware.md). The controller **moves the mouth
and head during startup**, before Wi-Fi connects.

The controller build requires two private, compile-time inputs:
`WIFI_SSID` (a 2.4 GHz network name) and `WIFI_PASSWORD`. In Fish, prompt for
them without putting the values in shell history or saving shell settings:

```fish
read -gx -P 'Wi-Fi SSID: ' WIFI_SSID
read -gxs -P 'Wi-Fi password: ' WIFI_PASSWORD
```

For Bash, use `read -r -p 'Wi-Fi SSID: ' WIFI_SSID` and
`read -r -s -p 'Wi-Fi password: ' WIFI_PASSWORD`, then
`export WIFI_SSID WIFI_PASSWORD`.

From the repository root, in that same terminal:

```sh
mise run build
# Once ESPFLASH_PORT identifies the ESP32:
mise run flash
```

Wi-Fi credentials are embedded **at compile time**; exporting variables on the
Mac does not create runtime environment variables on the ESP32. Rebuild and
reflash after changing credentials. Do not put credentials in `mise.toml`,
commit them, or share firmware binaries containing them. Clear the session
variables afterward with `set -e WIFI_SSID WIFI_PASSWORD` in Fish or
`unset WIFI_SSID WIFI_PASSWORD` in Bash. Setup, port listing, board detection,
and the blink/audio examples need no credentials; agents can build them without
access to your network secrets or hardware.

The serial log reports the ESP32's IP address. On the same network, open
`http://<ESP32_IP>:8080/`, or use the host client below.

## Run the host client

From the repository root:

```sh
mise exec -- python3 -m venv billy-cli/.venv
. billy-cli/.venv/bin/activate
python -m pip install -r billy-cli/requirements.txt
python billy-cli/billy_client.py compare-formats
# Requires the controller firmware running on the ESP32:
python billy-cli/billy_client.py --host <ESP32_IP> memory
```

`compare-formats` works without hardware. See the
[client README](billy-cli/README.md) for animation and payload commands.

## Hardware configuration

[`hardware.toml`](hardware.toml) preserves classic ESP32 GPIO assignments;
[`hardware-esp32s3.toml`](hardware-esp32s3.toml) provides the replacement S3
assignments. [Select the board](#select-the-board) before building or wiring.
The readable classic pin inventory is in
[`docs/hardware.md`](docs/hardware.md#canonical-esp32-pin-inventory-and-firmware-assignments).
The [S3 inventory](docs/hardware-esp32s3.md#s3-pin-inventory-and-proposed-firmware-assignments)
is separate. These assignments do not establish verified physical wiring.

After editing either TOML, regenerate both documentation tables from the
repository root:

```sh
cargo run --manifest-path tools/hardware-gen/Cargo.toml
```

To validate the configuration and check for stale tables without changing files:

```sh
cargo run --manifest-path tools/hardware-gen/Cargo.toml -- --check
```

CI runs this check. Do not edit the generated tables or duplicate GPIO
assignments elsewhere; edit the TOML and link to the hardware reference.

Building the controller automatically regenerates its typed Rust pin bindings
when the selected TOML or `HARDWARE_CONFIG` changes. A chip/target mismatch
fails the build rather than generating bindings for the wrong chip.
Building or running the firmware does **not**
rewrite tracked Markdown: documentation regeneration is an explicit step,
while CI prevents stale tables from passing.

## Further documentation

- [Hardware inventory, wiring uncertainties, and safety checks](docs/hardware.md)
- [Host CLI usage](billy-cli/README.md)
- [Buffered audio HTTP/TCP spike, protocol and gated experiment](docs/audio-streaming.md)
# Native audio-only host client

The Rust [`billy-client` library and `billy-cli` package](docs/audio-client.md)
prepare local MP3/PCM WAV natively and use the existing audio-only HTTP protocol.
They coexist with the Python scripts; no motors, ESP host toolchain, FFmpeg
runtime, async or TCP client is introduced.

```sh
# Offline preparation, metadata only; keep music local.
cargo +stable run --release --manifest-path billy-cli/Cargo.toml -- prepare "$LOCAL_SOURCE"
mise run check-audio-client
```

See [`billy-cli/README.md`](billy-cli/README.md) for play/status/identity-scoped
stop and sanitized reports. Software tests and a credential-free build do not
authorize hardware access or establish sustained/audible playback acceptance.

