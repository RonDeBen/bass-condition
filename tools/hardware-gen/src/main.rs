use hardware_gen::Hardware;
use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let check = match args.as_slice() {
        [] => false,
        [arg] if arg == "--check" => true,
        _ => return Err("usage: hardware-gen [--check]".into()),
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    for (source, document) in [
        ("hardware.toml", "docs/hardware.md"),
        ("hardware-esp32s3.toml", "docs/hardware-esp32s3.md"),
    ] {
        let hardware = Hardware::load(&root.join(source))?;
        let path = root.join(document);
        let original = std::fs::read_to_string(&path)?;
        let updated = hardware.update_document(&original, source)?;
        if check {
            if original != updated {
                return Err(format!(
                    "{document} tables are stale; run cargo run --manifest-path tools/hardware-gen/Cargo.toml"
                ).into());
            }
        } else {
            std::fs::write(&path, updated)?;
            println!("Updated {}", path.display());
        }
    }
    if check {
        println!("Both hardware configurations are valid and documentation is current.");
    }
    Ok(())
}
