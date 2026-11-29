use anyhow::Result;
use esp_idf_svc::hal::{delay::FreeRtos, gpio::PinDriver, peripherals::Peripherals};

fn main() -> Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let peripherals = Peripherals::take()?;
    // Diagnostic assumption only: the carrier's blue LED may be wired to GPIO2.
    let mut led = PinDriver::output(peripherals.pins.gpio2)?;
    log::info!("Blink test: toggling GPIO2; no Wi-Fi, motors, or audio");

    loop {
        led.set_high()?;
        log::info!("GPIO2 high");
        FreeRtos::delay_ms(500);
        led.set_low()?;
        log::info!("GPIO2 low");
        FreeRtos::delay_ms(500);
    }
}
