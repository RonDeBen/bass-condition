# ESP32-S3 dual USB-C N16R8 board

The owner reported replacing the possibly damaged classic ESP32 board on
2026-11-29 with the **ESP32-S3-DevKit N16R8 dual Type-C board** from
[Amazon B0CKXJLP4B](https://www.amazon.com/dp/B0CKXJLP4B).
N16R8 advertises **16 MB flash and 8 MB octal PSRAM**. The listing and supplied
pinout are reported evidence, not verification of the delivered module or
proof this carrier is an official Espressif DevKitC.

![Owner-supplied ESP32-S3 N16R8 pinout, component side facing viewer, antenna at top and two USB-C connectors at bottom](images/esp32s3-n16r8-pinout.png)

**Image provenance:** supplied by the project owner on 2026-11-29 with that
listing. Compare the physical module marking, all header labels, USB labels,
and buttons before wiring. With the component side facing you and USB at the
bottom, the supplied header order is:

| Position from top | Left header label | Right header label |
| --- | --- | --- |
| 1 | 3V3 | GND |
| 2 | 3V3 | TX / GPIO43 |
| 3 | RST | RX / GPIO44 |
| 4 | GPIO4 | GPIO1 |
| 5 | GPIO5 | GPIO2 |
| 6 | GPIO6 | GPIO42 |
| 7 | GPIO7 | GPIO41 |
| 8 | GPIO15 | GPIO40 |
| 9 | GPIO16 | GPIO39 |
| 10 | GPIO17 | GPIO38 |
| 11 | GPIO18 | GPIO37 |
| 12 | GPIO8 | GPIO36 |
| 13 | GPIO3 | GPIO35 |
| 14 | GPIO46 | GPIO0 |
| 15 | GPIO9 | GPIO45 |
| 16 | GPIO10 | GPIO48 |
| 17 | GPIO11 | GPIO47 |
| 18 | GPIO12 | GPIO21 |
| 19 | GPIO13 | GPIO20 / USB D+ |
| 20 | GPIO14 | GPIO19 / USB D- |
| 21 | 5V0 | GND |
| 22 | GND | GND |

These positions are a transcription of the supplied image, **not GPIO numbers**.
They are mirrored when viewed from the back.

## Selection and first connection

Keep the old [`hardware.toml`](../hardware.toml) for the classic ESP32.
The new [`hardware-esp32s3.toml`](../hardware-esp32s3.toml) contains proposed S3
motor/audio assignments; neither profile records verified physical connections.
Follow the [README board-selection instructions](../README.md#select-the-board)
to select the profile before building. The mise firmware tasks derive the MCU
and Cargo target from that file; the build rejects mismatched chip/target pairs.

Disconnect fish/audio wiring and external power while unpowered. Use one
data-capable USB cable and identify the **USB-to-UART** connector from the
physical labels for the initial serial-console test. The other connector is
native S3 USB; do not assume which is left/right from this image. Run
`mise run ports`, set the actual `ESPFLASH_PORT`, and run `mise run board-info`
before flashing. The result should identify ESP32-S3. No board has been
flashed or hardware-tested as part of this change.

The existing blink example toggles **GPIO2**, not the onboard RGB LED.
On this supplied pinout the addressable RGB LED is on GPIO48 and needs its
serial color protocol, not ordinary GPIO high/low. For the first test, use
serial blink logs without adding wiring; a steady power LED is expected.

The profile selects GPIOs and the S3 target only: it does **not** enable PSRAM,
change the flash-size/partition configuration to use all 16 MB, or allocate
larger audio buffers. Verify memory identity and ESP-IDF settings separately
before relying on the advertised capacities.

## Restrictions and wiring

The S3 is **not pin-compatible** with classic ESP32. GPIO22-25 do not exist.
GPIO26-37 are reserved here for module memory, including GPIO35-37 shown on
the header: N16R8 octal PSRAM makes them unavailable for external wiring.
The profile also reserves GPIO19/20 for native USB, GPIO43/44 for the UART
console, GPIO0/3/45/46 for startup, and GPIO48 for the onboard RGB LED.
GPIO46 is input-only. GPIO6-11 are usable application GPIOs on S3, unlike
their classic ESP32 flash reservation.

Use the generated signal table below when moving wires; do not copy the old
board's physical positions or GPIO assignments. Disconnect power before
changing wiring. All GPIO logic is 3.3 V, not 5 V tolerant.
The [DAC power, SCK, amplifier, and grounding checks](hardware.md#selected-audio-test-connections)
still apply, but select the **S3 table below** for the three I2S GPIOs.
The controller moves motors during startup; keep motor power disconnected
during blink/audio diagnostics.

## S3 pin inventory and proposed firmware assignments

This is the S3 silicon inventory (45 GPIOs), not physical header order.
Unassigned does not mean safe or physically disconnected.

<!-- hardware:begin -->

Generated from [`hardware-esp32s3.toml`](../hardware-esp32s3.toml); do not edit these tables.

| GPIO | Firmware signal | Application use | Restrictions / notes |
| --- | --- | --- | --- |
| 0 | - | Not assigned by application | Boot strapping pin; BOOT button. Reserved for startup. |
| 1 | - | Not assigned by application |  |
| 2 | - | Not assigned by application | Blink diagnostic output only; the supplied pinout does not show an LED here. |
| 3 | - | Not assigned by application | Boot strapping / JTAG-selection pin. Reserved for startup. |
| 4 | - | Not assigned by application |  |
| 5 | `mouth_enable` | Mouth PWM enable | Proposed connection; unlike classic ESP32, GPIO5 is not a strapping pin. |
| 6 | `head_in3` | Head/torso direction IN3 | Proposed replacement for classic ESP32 GPIO25. |
| 7 | `mouth_in2` | Mouth direction IN2 | Proposed replacement for classic ESP32 GPIO26; GPIO26 is reserved for memory on S3. |
| 8 | `mouth_in1` | Mouth direction IN1 | Proposed replacement for classic ESP32 GPIO27; GPIO27 is reserved for memory on S3. |
| 9 | `audio_din` | I2S data output to DAC DIN | Proposed replacement for classic ESP32 GPIO23, which does not exist on S3. |
| 10 | - | Not assigned by application |  |
| 11 | - | Not assigned by application |  |
| 12 | - | Not assigned by application |  |
| 13 | - | Not assigned by application |  |
| 14 | `head_in4` | Head/torso direction IN4 | Retains classic ESP32 assignment; physical connection unverified. |
| 15 | - | Not assigned by application | Optional 32 kHz crystal function; historical P15 audio wire is not the selected LRCK connection. |
| 16 | `head_enable` | Head/torso PWM enable | Retains classic ESP32 assignment; physical connection unverified. |
| 17 | `audio_lrck` | I2S DAC LRCK / word-select output | Proposed replacement for classic ESP32 GPIO19; preserves S3 native USB. |
| 18 | `audio_bck` | I2S DAC BCK / bit-clock output | Retains classic ESP32 assignment; physical connection unverified. |
| 19 | - | Not assigned by application | Native USB D-; reserved for the ESP32-S3 USB connector. |
| 20 | - | Not assigned by application | Native USB D+; reserved for the ESP32-S3 USB connector. |
| 21 | - | Not assigned by application |  |
| 26 | - | Not assigned by application | Reserved for module flash/PSRAM; not exposed in the supplied header pinout. |
| 27 | - | Not assigned by application | Reserved for module flash/PSRAM; not exposed in the supplied header pinout. |
| 28 | - | Not assigned by application | Reserved for module flash/PSRAM; not exposed in the supplied header pinout. |
| 29 | - | Not assigned by application | Reserved for module flash/PSRAM; not exposed in the supplied header pinout. |
| 30 | - | Not assigned by application | Reserved for module flash/PSRAM; not exposed in the supplied header pinout. |
| 31 | - | Not assigned by application | Reserved for module flash/PSRAM; not exposed in the supplied header pinout. |
| 32 | - | Not assigned by application | Reserved for module flash/PSRAM; not exposed in the supplied header pinout. |
| 33 | - | Not assigned by application | Reserved for octal memory; not exposed in the supplied header pinout. |
| 34 | - | Not assigned by application | Reserved for octal memory; not exposed in the supplied header pinout. |
| 35 | - | Not assigned by application | Reserved for N16R8 octal PSRAM even though shown on the header; do not wire. |
| 36 | - | Not assigned by application | Reserved for N16R8 octal PSRAM even though shown on the header; do not wire. |
| 37 | - | Not assigned by application | Reserved for N16R8 octal PSRAM even though shown on the header; do not wire. |
| 38 | - | Not assigned by application | Output-capable on S3; not the classic ESP32 input-only restriction. |
| 39 | - | Not assigned by application | JTAG MTCK alternate function. |
| 40 | - | Not assigned by application | JTAG MTDO alternate function. |
| 41 | - | Not assigned by application | JTAG MTDI alternate function. |
| 42 | - | Not assigned by application | JTAG MTMS alternate function. |
| 43 | - | Not assigned by application | UART0 TX; reserved for USB-to-UART flashing and console. |
| 44 | - | Not assigned by application | UART0 RX; reserved for USB-to-UART flashing and console. |
| 45 | - | Not assigned by application | Boot strapping pin; affects VDD_SPI selection. Reserved for startup. |
| 46 | - | Not assigned by application | Input only and boot strapping pin; never use for motor/audio outputs. |
| 47 | - | Not assigned by application |  |
| 48 | - | Not assigned by application | Addressable RGB LED in supplied pinout; reserved. GPIO high/low blink cannot drive its color protocol. |

| Non-GPIO label | Meaning / status |
| --- | --- |
| 3V3 (two pins) | 3.3 V supply labels; never apply 5 V here. |
| 5V0 / 5V | Carrier power pin, not a GPIO. Verify USB-derived voltage and power arrangement before using it; do not combine external power and USB by assumption. |
| GND (four pins) | Ground/reference labels; not speaker-output terminals. |
| RST / EN | Chip enable/reset; not a GPIO. |
| USB-to-UART / native USB | Two USB-C connectors with different interfaces. Identify from physical labels; do not infer their role from left/right position. |
| DAC GND | Connect PCM5102 module GND to ESP32 GND after checking existing ground paths. |
| DAC SCK | Tie PCM5102 SCK to DAC GND for three-wire I2S unless already grounded by a jumper; no ESP32 MCLK GPIO. |
| DAC VIN | Separate module power terminal. Use USB-derived 5 V only after verifying both DAC VIN rating and the carrier supply pin; amplifier power is not an assumed substitute. |

<!-- hardware:end -->

Edit the selected TOML, not these generated tables. Regenerate and check
**both** board references from the repository root:

```sh
cargo run --manifest-path tools/hardware-gen/Cargo.toml
cargo run --manifest-path tools/hardware-gen/Cargo.toml -- --check
```

## References

- [Owner-supplied product listing](https://www.amazon.com/dp/B0CKXJLP4B)
  and pinout above: reported replacement-board evidence.
- [Espressif ESP32-S3-DevKitC-1 v1.0 reference](https://docs.espressif.com/projects/esp-dev-kits/en/latest/esp32s3/esp32-s3-devkitc-1/user_guide_v1.0.html):
  GPIO35-37 octal-memory restrictions, GPIO48 addressable LED, and USB
  interfaces on that carrier; not proof of this clone's power circuit.
- [ESP-IDF v5.3.2 S3 GPIO reference](https://docs.espressif.com/projects/esp-idf/en/v5.3.2/esp32s3/api-reference/peripherals/gpio.html):
  silicon inventory and GPIO restrictions.
