use anyhow::{Context, Result};
use esp_idf_svc::hal::{
    delay::TickType,
    gpio::{AnyIOPin, Pin},
    i2s::{
        config::{
            Config, DataBitWidth, SlotMode, StdClkConfig, StdConfig, StdGpioConfig, StdSlotConfig,
        },
        I2sDriver, I2sTx,
    },
    peripherals::Peripherals,
};

#[allow(dead_code)]
#[path = "../src/billy/hardware.rs"]
mod hardware;
#[path = "audio/tone.rs"]
mod tone;

use tone::{Channel, Tone, SAMPLE_RATE};

const BUFFER_FRAMES: usize = 240;
const WRITE_TIMEOUT: u32 = 1000;

fn write_frames(
    i2s: &mut I2sDriver<'_, I2sTx>,
    frames: impl Iterator<Item = [u8; 4]>,
) -> Result<()> {
    let mut buffer = [0; BUFFER_FRAMES * 4];
    let mut used = 0;
    for frame in frames {
        buffer[used..used + 4].copy_from_slice(&frame);
        used += 4;
        if used == buffer.len() {
            i2s.write_all(&buffer, TickType::new_millis(WRITE_TIMEOUT.into()).ticks())
                .context("I2S write failed")?;
            used = 0;
        }
    }
    if used != 0 {
        i2s.write_all(
            &buffer[..used],
            TickType::new_millis(WRITE_TIMEOUT.into()).ticks(),
        )
        .context("I2S final write failed")?;
    }
    Ok(())
}

fn silence(i2s: &mut I2sDriver<'_, I2sTx>) -> Result<()> {
    write_frames(i2s, std::iter::repeat([0; 4]).take(SAMPLE_RATE as usize))
}

fn main() -> Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let peripherals = Peripherals::take()?;
    let pins = hardware::AudioPins::take(peripherals.pins);
    log::info!(
        "Audio test: BCK=GPIO{}, LRCK=GPIO{}, DIN=GPIO{}; no Wi-Fi or motor control",
        pins.audio_bck.pin(),
        pins.audio_lrck.pin(),
        pins.audio_din.pin()
    );
    log::info!("PCM5102: SCK grounded, FMT low, XSMT high; check VIN supply before powering");
    log::info!("Turn amplifier volume down; test starts after 5 seconds of silence");

    let config = StdConfig::new(
        Config::default().auto_clear(true),
        StdClkConfig::from_sample_rate_hz(SAMPLE_RATE),
        StdSlotConfig::philips_slot_default(DataBitWidth::Bits16, SlotMode::Stereo),
        StdGpioConfig::default(),
    );
    let mut i2s = I2sDriver::new_std_tx(
        peripherals.i2s0,
        &config,
        pins.audio_bck,
        pins.audio_din,
        AnyIOPin::none(),
        pins.audio_lrck,
    )
    .context("Could not configure I2S transmitter")?;
    i2s.tx_enable().context("Could not start I2S transmitter")?;
    for _ in 0..5 {
        silence(&mut i2s)?;
    }

    for (label, channel, start, end, amplitude, seconds) in [
        (
            "LEFT only: 440 Hz, -30 dBFS",
            Channel::Left,
            440.0,
            440.0,
            1024,
            2,
        ),
        (
            "RIGHT only: 660 Hz, -30 dBFS",
            Channel::Right,
            660.0,
            660.0,
            1024,
            2,
        ),
        (
            "BOTH: 200-2000 Hz sweep, -24 dBFS",
            Channel::Both,
            200.0,
            2000.0,
            2048,
            4,
        ),
        (
            "BOTH: 440 Hz, -36 dBFS",
            Channel::Both,
            440.0,
            440.0,
            512,
            2,
        ),
        (
            "BOTH: 440 Hz, -30 dBFS",
            Channel::Both,
            440.0,
            440.0,
            1024,
            2,
        ),
        (
            "BOTH: 440 Hz, -24 dBFS",
            Channel::Both,
            440.0,
            440.0,
            2048,
            2,
        ),
        (
            "BOTH: 440 Hz, -18 dBFS",
            Channel::Both,
            440.0,
            440.0,
            4096,
            2,
        ),
    ] {
        log::info!("{label}");
        write_frames(&mut i2s, Tone::new(channel, start, end, amplitude, seconds))?;
        silence(&mut i2s)?;
    }

    log::info!("Audio test complete; remaining silent. Press EN/RESET to repeat.");
    loop {
        silence(&mut i2s)?;
    }
}
