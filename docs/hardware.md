# Hardware inventory and wiring

This is a reconstruction record, not yet a verified assembly guide. Keep
reported connections separate from firmware assignments and proposed wiring.
Do not power the reconstructed system until board identities, supply voltages,
polarity, and connections have been checked.

## Evidence and status

- **Reported:** described by the project owner; not independently inspected.
- **Code:** assigned in the firmware; does not establish the physical wiring.
- **Unverified:** identification, connection, or behavior still needs checking.

The starting inventory and connection notes below were reported on 2026-11-27.
No hardware operation has been verified during this documentation pass.

## ESP32 and orientation reference

**Legacy board:** this section and `hardware.toml` preserve the classic ESP32
reference. On 2026-11-29 the owner reported a replacement ESP32-S3 dual USB-C
N16R8 board, believing the old board may have failed. Use the
[separate S3 pinout and profile](hardware-esp32s3.md) for that board; the two
boards are not pin-compatible.

**Reported identification:** ESP-32S / WROOM32. The exact development-board
manufacturer and revision remain unverified. The owner identified the board as
the [38-pin ESP32 USB-C board in Amazon listing B0DG8LRV2F](https://www.amazon.com/dp/B0DG8LRV2F?th=1)
and reported that the following supplier pinout matches the labels on its back.
Use this owner-supplied product identification and pinout as the board reference,
not identification inferred from the overview photo.

![Owner-supplied pinout for the listed 38-pin ESP32 board, component side facing the viewer with USB at the bottom](images/esp32-amazon-pinout.png)

**Image provenance:** supplied by the project owner on 2026-11-27 in association
with that listing; physical label match reported by the owner. The original
[earlier pinout image](images/esp32-user-supplied-pinout.png) is retained as a
secondary reference with unknown original publisher.

In this reference image:

- The component side faces the viewer.
- The USB connector is at the bottom; the antenna end is at the top.
- The top-left header label is 3.3V; the bottom-left label is 5V.
- The top-right header label is GND.

Before using it, compare both physical header rows, pin count, printed labels,
and USB/button placement against the actual board. A bottom-side view mirrors
left and right; rotating the board also changes their apparent positions.
Use the printed IO/GPIO labels when locating connections. The diagram's gray
pin-number column is not a GPIO-number column.

Use GPIO numbers and printed board labels in connection records, not just
physical positions. The reported label **P15** has not yet been confirmed to
mean **GPIO15** on this board.

## Component inventory

| Component | Reported details | Still needed |
| --- | --- | --- |
| ESP32 development board | Owner-identified Amazon B0DG8LRV2F, 38-pin ESP32 USB-C board; supplied pinout reportedly matches back labels | Manufacturer/revision and power arrangement |
| Replacement ESP32-S3 board | Owner-reported Amazon B0CKXJLP4B, dual USB-C N16R8; [separate supplied pinout](hardware-esp32s3.md) | Delivered module marking, carrier revision/power arrangement, wiring and operation |
| I2S DAC board | Owner identifies DAOKI PCM5102 / GY-PCM5102 PHAT module; 3.5 mm jack; SCK, BCK, DIN, LRCK, GND, VIN header | Both-side photos, physical chip marking, board revision/regulator, VIN rating, jumper settings |
| Amplifier | LQ-AMP10W; power and ground connected | Photos of labels/chip/terminals, model documentation, supply requirements, output topology |
| Speaker A | White/green wire pair | Amplifier terminal labels, speaker polarity, impedance and power rating |
| Speaker B | Blue/white wire pair | Amplifier terminal labels, speaker polarity, impedance and power rating |
| Power distribution | Two power cables coming from a splitter | Supply label, voltage/current rating, polarity, splitter type, destination of each branch |
| Motor driver and fish mechanism | Mouth and torso/tail movement previously reported | Driver model, supply, motor connections, relationship between torso/head and tail |

## Audio signal path

![Overview of the reported audio wiring before reconstruction](images/audio-wiring-2026-11-27.jpg)

**Photo provenance:** owner-supplied `IMG_6692.png`, saved as a resized JPEG on
2026-11-27. This records the pre-test arrangement, not the newly selected wiring.
It is not used to establish the controller model.

The owner identifies this board as a **DAOKI PCM5102 / GY-PCM5102 PHAT I2S DAC**
on 2026-11-27. This is a reported product identity, not inspection of the
physical chip, regulator, or jumper settings.
An I2S DAC converts digital audio from the ESP32 into analog audio for the
amplifier; its 3.5 mm jack would normally be an **output**, not an input.

The intended digital path is incomplete. The analog cable and speaker pairs
are reported as already attached:

```mermaid
flowchart LR
    ESP["ESP32"]
    DAC["DAOKI GY-PCM5102 DAC<br/>owner-reported model"]
    AMP["LQ-AMP10W amplifier"]
    A["Speaker A<br/>white / green pair"]
    B["Speaker B<br/>blue / white pair"]
    ESP -.->|"Intended I2S; only LRCK to P15 reported"| DAC
    DAC -->|"3.5 mm cable; direction inferred"| AMP
    AMP -->|"Reported pair; channel / polarity unknown"| A
    AMP -->|"Reported pair; channel / polarity unknown"| B
```

This is a signal-path diagram, not a power schematic or physical pinout.
Do not infer any power or ground connection from its arrows.

### Audio-board header record

| Audio-board label | Signal role; confirm against exact module | Reported current connection |
| --- | --- | --- |
| SCK | System/master clock; not the same as BCK | Not reported; physical state needs inspection |
| BCK | Bit clock | Jumper attached to audio board; other end unconnected |
| DIN | Digital audio data input | Jumper attached to audio board; other end unconnected |
| LRCK | Left/right clock, also called word select | Connected to ESP32 label P15; GPIO identity unverified |
| GND | Power/logic ground | Jumper attached to audio board; other end unconnected |
| VIN | Module power input | Jumper attached to audio board; other end unconnected |

### Selected audio-test connections

The `audio_bck`, `audio_lrck`, and `audio_din` entries in the
[generated pin inventory below](#canonical-esp32-pin-inventory-and-firmware-assignments)
are the source of truth for the classic-board test. For the replacement board,
use the [S3 signal table](hardware-esp32s3.md#s3-pin-inventory-and-proposed-firmware-assignments)
instead. They reserve unused output-capable
ESP32 pins, avoiding the motor assignments, flash, console, and boot-strapping
pins. They are **selected for testing**, not verified working connections.

With power disconnected:

1. Connect DAC **BCK** to the configured `audio_bck` GPIO.
2. Move the DAC **LRCK** wire from the reported P15 connection to the configured
   `audio_lrck` GPIO.
3. Connect DAC **DIN** to the configured `audio_din` GPIO. DIN is the DAC input;
   the corresponding ESP32 signal is its I2S data **output**.
4. Connect DAC **GND** to ESP32 **GND** for the I2S reference, after checking
   existing power/ground paths. Do not use a speaker-output terminal.
5. Tie DAC **SCK** to DAC **GND**, unless a module jumper already grounds it.
   SCK is the master/system clock, not BCK. This test does not output MCLK:
   the PCM5102 generates its internal system clock from BCK with SCK held low.
6. Connect DAC **VIN** only after confirming the actual module's accepted input
   voltage. On a verified 5 V-capable regulated module, the intended source
   is the ESP32 carrier's USB-derived **5V** supply pin, provided that pin is
   confirmed to supply 5 V. VIN is **not a GPIO**. Do not combine USB with
   external carrier power, or copy the amplifier's supply to DAC VIN.

All three digital signals use 3.3 V logic. The
[TI PCM5102A datasheet](https://www.ti.com/document-viewer/PCM5102A/datasheet/detailed_description)
documents three-wire clocking with SCK grounded and I2S format with **FMT low**;
**XSMT high** enables playback. For this test, use **DEMP low** (no de-emphasis);
**FLT low** selects the normal filter. Check the board's labeled solder jumpers
or option pins before changing them; never short a high-strapped pin to GND.
High means the DAC's 3.3 V logic rail, **not VIN when VIN is 5 V**.

A [comparable six-pin PCM5102 module manual](https://shillehtek.com/blogs/shillehtek-product-manuals/pcm5102-i2s-stereo-dac-presoldered-module-manual)
accepts 3.3-5 V on VIN and uses 5 V from an ESP32. That is **not a DAOKI
revision-specific specification**: the bare chip uses 3.3 V supplies and is
not evidence that any module accepts 5 V. Confirm the DAOKI VIN rating and
regulator before applying 5 V. Leave VIN disconnected until this is resolved.
Keep I2S jumpers short, disconnect motor power, and start with amplifier
volume at minimum.

The standalone [audio test and run instructions](../README.md#second-test-pcm5102-stereo-audio-no-wi-fi-or-motors)
use 48 kHz, signed 16-bit stereo Philips I2S: LRCK is approximately 48 kHz
and BCK approximately 1.536 MHz (32 bits per stereo frame). The jack feeds
the amplifier's line input, and the amplifier drives the two speakers.
Playback and the physical left/right speaker mapping remain unverified.

### Recovering the working audio baseline

The owner recalls audio working with an Arduino IDE example, followed by
trouble with the Rust version. The owner believes the sketch was on another
computer; its pin assignments have not been recovered. No Arduino sketch was
found in the current checkout,
available local Git history, or the standard `~/Documents/Arduino` and
`~/Arduino` sketchbook locations during this documentation pass.

If the original sketch or example link becomes available, retain it as a baseline.
Look for `setPinout(...)`, `bck_io_num`, `ws_io_num`, `data_out_num`, or
`I2S.setPins(...)`, and record which library/API interprets their arguments.
Also retain the board selection, library version, sample format, and DAC
jumper settings. Argument order is not interchangeable between APIs.

An I2S connection normally needs BCK, LRCK, and DIN, plus module power and
ground. It does **not** necessarily need a separate ESP32 connection for SCK:
the reported PCM5102 can derive its system clock from BCK when SCK is grounded,
as used by the new test. Do not wire every header pin to an arbitrary GPIO.

The controller still contains planned audio notes and audio fields in command
models without integrated playback. The new standalone `audio` example is
independent of network streaming and motor control.
The proposed audio pinout in `PROJECT_STATUS.md` is not evidence of
the formerly working Arduino configuration.

Use the newly selected canonical audio assignments for a replacement audio-only
test. If the old sketch is recovered, adapt its pin configuration to these
assignments rather than adding an independent pin map. Compare its verified
audio format and DAC settings with the standalone test before adding
network streaming or motor synchronization.

### Amplifier, speakers, and grounds

- A 3.5 mm cable connects the audio board and LQ-AMP10W.
- Amplifier power and ground are reported connected; their supply is unverified.
- One output has a white/green pair to one speaker.
- Another output has a blue/white pair to another speaker.
- The description of a "complete loop" needs a photo or terminal-to-terminal
  trace to distinguish ordinary two-wire speaker connections from other wiring.
- A green jumper is attached to amplifier ground. Its other endpoint is unknown.
- The owner recalls trying to follow a left/right convention, but channel
  assignment and speaker polarity have not been established.

Wire color is an identifier, not proof of polarity, channel, or ground.
Each speaker normally has two connections to its own amplifier output channel.
**Do not join speaker terminals to ground, to the green ground jumper, or to
each other.** Some amplifiers use bridged outputs, where neither speaker
terminal is ground. Confirm this amplifier's output topology first.

A shared signal reference is required between the ESP32 and audio board;
the selected test connects their GND pins. The wider system grounding is not
verified. The 3.5 mm cable may already carry a
signal-ground connection to the amplifier. Do not add ground links or combine
supply outputs based solely on the recollection of making ground uniform.

The splitter description does not establish whether both branches share one
supply, their voltage, their polarity, or which devices they power.

## Canonical ESP32 pin inventory and firmware assignments

[`hardware.toml`](../hardware.toml) is the editable source for classic ESP32 GPIO
assignments; the [S3 profile and inventory](hardware-esp32s3.md) are separate.
`signal` names the firmware role or reservation (for example, `head_enable`);
`description` explains that role; `notes` records restrictions or uncertainty.
Omitting `signal` means the application does not assign that GPIO. It does
**not** mean the pin is physically disconnected or safe to use.

The inventory covers all 34 GPIOs on classic ESP32 silicon, including reserved
and input-only pins, not the physical header order of the unverified carrier.
GPIO20, GPIO24, and GPIO28-31 do not exist on this chip. Three I2S/audio GPIOs
are used by the standalone audio test; playback is not hardware-verified. Power and reset
labels are listed separately and never become GPIO bindings. Actual wire
colors, endpoints, and the audio-board VIN supply remain unverified.

The six motor assignments were migrated from
[`BillyBass::new`](../billy-controller/src/billy/mod.rs) without changing pins.
They are **code assignments only**; verify driver terminals and physical
wiring separately.

<!-- hardware:begin -->

Generated from [`hardware.toml`](../hardware.toml); do not edit these tables.

| GPIO | Firmware signal | Application use | Restrictions / notes |
| --- | --- | --- | --- |
| 0 | - | Not assigned by application | Boot strapping pin; commonly connected to the BOOT button. |
| 1 | - | Not assigned by application | UART0 TX; normally used for flashing and console output. |
| 2 | - | Not assigned by application | Boot strapping pin. |
| 3 | - | Not assigned by application | UART0 RX; normally used for flashing and console input. |
| 4 | - | Not assigned by application |  |
| 5 | `mouth_enable` | Mouth PWM enable | Boot strapping pin; connected circuitry can affect startup. |
| 6 | - | Not assigned by application | Reserved for module SPI flash; do not use for application wiring. |
| 7 | - | Not assigned by application | Reserved for module SPI flash; sometimes labeled D0. |
| 8 | - | Not assigned by application | Reserved for module SPI flash; sometimes labeled D1. |
| 9 | - | Not assigned by application | Reserved for module SPI flash; sometimes labeled D2. |
| 10 | - | Not assigned by application | Reserved for module SPI flash; sometimes labeled D3. |
| 11 | - | Not assigned by application | Reserved for module SPI flash; sometimes labeled CMD. |
| 12 | - | Not assigned by application | Boot strapping / JTAG pin; boot level affects flash supply selection. |
| 13 | - | Not assigned by application | JTAG alternate function. |
| 14 | `head_in4` | Head/torso direction IN4 | JTAG alternate function. |
| 15 | - | Not assigned by application | Boot strapping / JTAG pin. Historical audio LRCK wire was reported on P15; move it to the configured audio_lrck pin for the new test. |
| 16 | `head_enable` | Head/torso PWM enable | Usable on WROOM; reserved on WROVER/PSRAM variants. Confirm the actual module. |
| 17 | - | Not assigned by application | Usable on WROOM; reserved on WROVER/PSRAM variants. Confirm the actual module. |
| 18 | `audio_bck` | I2S DAC BCK / bit-clock output | Used by the standalone PCM5102 audio test; connect to DAC BCK. Physical wiring and playback not yet verified. |
| 19 | `audio_lrck` | I2S DAC LRCK / word-select output | Used by the standalone PCM5102 audio test; connect to DAC LRCK instead of the reported P15 connection. Physical wiring and playback not yet verified. |
| 21 | - | Not assigned by application |  |
| 22 | - | Not assigned by application |  |
| 23 | `audio_din` | I2S data output from ESP32 to DAC DIN | Used by the standalone PCM5102 audio test; connect to DAC DIN. Physical wiring and playback not yet verified. |
| 25 | `head_in3` | Head/torso direction IN3 | Also supports DAC1; not available for audio while assigned to this motor. |
| 26 | `mouth_in2` | Mouth direction IN2 | Also supports DAC2; not available for audio while assigned to this motor. |
| 27 | `mouth_in1` | Mouth direction IN1 |  |
| 32 | - | Not assigned by application |  |
| 33 | - | Not assigned by application |  |
| 34 | - | Not assigned by application | Input only; no internal pull-up/down. |
| 35 | - | Not assigned by application | Input only; no internal pull-up/down. |
| 36 | - | Not assigned by application | Input only; no internal pull-up/down; commonly labeled VP. |
| 37 | - | Not assigned by application | Input only; no internal pull-up/down; not exposed on WROOM-32 module headers. |
| 38 | - | Not assigned by application | Input only; no internal pull-up/down; not exposed on WROOM-32 module headers. |
| 39 | - | Not assigned by application | Input only; no internal pull-up/down; commonly labeled VN. |

| Non-GPIO label | Meaning / status |
| --- | --- |
| 3V3 / 3.3V | 3.3 V supply label; actual carrier power arrangement unverified. |
| 5V / VIN | Carrier power label, not a GPIO. Confirm the exact board and allowed supply before connecting; audio-board VIN is a separate terminal. |
| GND | Ground/reference label; actual system grounding and wire endpoints unverified. |
| EN | Chip enable/reset, not a GPIO; not controlled by the application. |
| DAC GND | Connect PCM5102 module GND to ESP32 GND for the I2S reference; not a speaker-output terminal. |
| DAC SCK | Tie PCM5102 SCK to DAC GND for the three-wire I2S test, unless already grounded by a module jumper; no ESP32 MCLK GPIO. |
| DAC VIN | Owner-reported DAOKI GY-PCM5102 module power input, not a GPIO. Use ESP32 USB-derived 5V only after confirming the module accepts 5V and the carrier pin supplies it. Board revision/regulator and supply remain unverified; never use amplifier power by assumption. |

<!-- hardware:end -->

### Updating the reference

Edit the appropriate board TOML, then regenerate both references from the repository root:

```sh
cargo run --manifest-path tools/hardware-gen/Cargo.toml
```

The controller's `build.rs` uses the same generator to create typed Rust pin
bindings in Cargo's build directory. Firmware pin types and pin selection both
come from the TOML; no generated Rust file needs to be committed. The current
schema recognizes the six existing motor signals and an optional complete group
of three I2S audio signals. Audio reservations generate typed aliases but are
not taken by `MotorPins`; integrating an audio driver will require preserving
and passing its pins separately rather than consuming all pins through the
motor initialization path.

CI validates the configuration and checks that the tables are current:

```sh
cargo run --manifest-path tools/hardware-gen/Cargo.toml -- --check
```

Do not edit generated tables or repeat GPIO assignments in other documents;
link to this section instead. Boot strapping, console, and module-specific
restrictions still require hardware review: validation rejects flash and
input-only motor and audio pins, but cannot verify physical wiring or board identity.

The firmware calls one motor "head"; its mechanical relationship to the torso
and tail remains to be documented.

The conflicting speculative audio mapping formerly in
[`PROJECT_STATUS.md`](../PROJECT_STATUS.md) has been removed. Future audio
assignments must be changed in the canonical configuration, with their
verification status recorded, not selected independently in documentation.

**Startup movement:** [`main.rs`](../billy-controller/src/main.rs) automatically
commands head and mouth movement before connecting to Wi-Fi. Do not assume
flashing or restarting the board will leave connected motors stationary.

## Checks before this becomes an assembly guide

1. Photograph both sides of each board and all terminal labels with power removed.
2. Identify the actual ESP32 carrier and confirm the saved image matches it.
3. Record supply voltage, current rating, connector polarity, and splitter branches.
4. Identify the audio board and amplifier; confirm their power, logic, clock,
   and speaker-output requirements from matching documentation.
5. Trace every wire endpoint with power removed, including the green ground
   jumper, speaker pairs, and the wire on P15.
6. Record a verified power/ground plan and a conflict-free GPIO map before
   connecting the currently loose wires or applying power.

## References

- [Owner-identified ESP32 board listing](https://www.amazon.com/dp/B0DG8LRV2F?th=1)
  and [associated supplied pinout](images/esp32-amazon-pinout.png): primary board
  reference, with physical label match reported by the owner.
- [Earlier user-supplied ESP32 pinout](images/esp32-user-supplied-pinout.png):
  retained secondary reference; original publisher unknown.
- [Espressif ESP32-DevKitC V4 guide](https://docs.espressif.com/projects/esp-dev-kits/en/latest/esp32/esp32-devkitc/user_guide.html):
  manufacturer reference for that specific carrier, not proof this board is a DevKitC.
- [Espressif classic ESP32 GPIO summary](https://docs.espressif.com/projects/esp-idf/en/v5.3.2/esp32/api-reference/peripherals/gpio.html):
  silicon GPIO inventory, boot strapping, flash, console, and input-only restrictions.
- [TI PCM5102A product page and datasheet](https://www.ti.com/product/PCM5102A):
  candidate chip reference, pending identification.
- [Adafruit PCM510x pinout guide](https://learn.adafruit.com/adafruit-pcm510x-i2s-dac/pinouts):
  explains I2S signals and line-level output on Adafruit's boards. Its VIN range,
  header layout, and configuration do not establish those of this unidentified module.
