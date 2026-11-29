use std::env;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    println!("cargo:rerun-if-env-changed=HARDWARE_CONFIG");
    let hardware_path = manifest
        .join("..")
        .join(env::var("HARDWARE_CONFIG").unwrap_or_else(|_| "hardware.toml".into()));
    println!("cargo:rerun-if-changed={}", hardware_path.display());
    println!("cargo:rerun-if-env-changed=WIFI_SSID");
    println!("cargo:rerun-if-env-changed=WIFI_PASSWORD");
    println!("cargo:rerun-if-env-changed=AUDIO_SLOTS");
    let hardware = hardware_gen::Hardware::load(&hardware_path)?;
    hardware.validate_target(&env::var("TARGET")?)?;
    let output = PathBuf::from(env::var("OUT_DIR")?).join("hardware.rs");
    std::fs::write(output, hardware.rust_bindings())?;

    embuild::espidf::sysenv::output();

    Ok(())
}
