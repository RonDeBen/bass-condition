use serde::Deserialize;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

const START: &str = "<!-- hardware:begin -->";
const END: &str = "<!-- hardware:end -->";
const ESP32_GPIOS: &[u8] = &[
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 21, 22, 23, 25, 26, 27,
    32, 33, 34, 35, 36, 37, 38, 39,
];
const ESP32S3_GPIOS: &[u8] = &[
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 26, 27, 28, 29,
    30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48,
];

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Signal {
    HeadEnable,
    HeadIn3,
    HeadIn4,
    MouthEnable,
    MouthIn1,
    MouthIn2,
    AudioBck,
    AudioLrck,
    AudioDin,
}

impl Signal {
    const MOTOR: [Self; 6] = [
        Self::HeadEnable,
        Self::HeadIn3,
        Self::HeadIn4,
        Self::MouthEnable,
        Self::MouthIn1,
        Self::MouthIn2,
    ];

    const AUDIO: [Self; 3] = [Self::AudioBck, Self::AudioLrck, Self::AudioDin];

    fn name(self) -> &'static str {
        match self {
            Self::HeadEnable => "head_enable",
            Self::HeadIn3 => "head_in3",
            Self::HeadIn4 => "head_in4",
            Self::MouthEnable => "mouth_enable",
            Self::MouthIn1 => "mouth_in1",
            Self::MouthIn2 => "mouth_in2",
            Self::AudioBck => "audio_bck",
            Self::AudioLrck => "audio_lrck",
            Self::AudioDin => "audio_din",
        }
    }

    fn type_name(self) -> &'static str {
        match self {
            Self::HeadEnable => "HeadEnable",
            Self::HeadIn3 => "HeadIn3",
            Self::HeadIn4 => "HeadIn4",
            Self::MouthEnable => "MouthEnable",
            Self::MouthIn1 => "MouthIn1",
            Self::MouthIn2 => "MouthIn2",
            Self::AudioBck => "AudioBck",
            Self::AudioLrck => "AudioLrck",
            Self::AudioDin => "AudioDin",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    gpio: u8,
    signal: Option<Signal>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    notes: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OtherLabel {
    label: String,
    description: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hardware {
    chip: String,
    pins: Vec<Pin>,
    other_labels: Vec<OtherLabel>,
}

impl Hardware {
    pub fn parse(source: &str) -> Result<Self, String> {
        let mut hardware: Self = toml::from_str(source).map_err(|error| error.to_string())?;
        hardware.validate()?;
        hardware.pins.sort_by_key(|pin| pin.gpio);
        Ok(hardware)
    }

    pub fn load(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let source = std::fs::read_to_string(path)?;
        Self::parse(&source).map_err(|error| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{}: {error}", path.display()),
            )
            .into()
        })
    }

    pub fn validate_target(&self, target: &str) -> Result<(), String> {
        let expected = format!("xtensa-{}-espidf", self.chip);
        if target != expected {
            return Err(format!(
                "hardware chip {} requires target {expected}, got {target}; use the mise firmware tasks",
                self.chip
            ));
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        let inventory = match self.chip.as_str() {
            "esp32" => ESP32_GPIOS,
            "esp32s3" => ESP32S3_GPIOS,
            _ => return Err(format!("unsupported chip {}", self.chip)),
        };
        let mut gpios = BTreeSet::new();
        let mut signals = BTreeSet::new();
        for pin in &self.pins {
            if !inventory.contains(&pin.gpio) {
                return Err(format!("GPIO{} does not exist on {}", pin.gpio, self.chip));
            }
            if !gpios.insert(pin.gpio) {
                return Err(format!("duplicate GPIO{} entry", pin.gpio));
            }
            if let Some(signal) = pin.signal {
                let restriction = match self.chip.as_str() {
                    "esp32" if (6..=11).contains(&pin.gpio) || pin.gpio >= 34 => {
                        Some("reserved for flash or input-only")
                    }
                    "esp32s3" if (26..=37).contains(&pin.gpio) => {
                        Some("reserved for module memory")
                    }
                    "esp32s3" if [0, 3, 45, 46].contains(&pin.gpio) => {
                        Some("reserved for boot strapping or input-only")
                    }
                    "esp32s3" if [19, 20].contains(&pin.gpio) => Some("reserved for native USB"),
                    "esp32s3" if [43, 44].contains(&pin.gpio) => Some("reserved for UART console"),
                    "esp32s3" if pin.gpio == 48 => Some("reserved for board RGB LED"),
                    "esp32" | "esp32s3" => None,
                    _ => unreachable!(),
                };
                if let Some(reason) = restriction {
                    return Err(format!(
                        "{} cannot use GPIO{}: {reason}",
                        signal.name(),
                        pin.gpio
                    ));
                }
                if !signals.insert(signal) {
                    return Err(format!("duplicate signal {}", signal.name()));
                }
                if pin.description.trim().is_empty() {
                    return Err(format!("{} needs a description", signal.name()));
                }
            } else if !pin.description.is_empty() {
                return Err(format!(
                    "GPIO{} has a description but no signal; use notes for unassigned pins",
                    pin.gpio
                ));
            }
        }
        for gpio in inventory {
            if !gpios.contains(gpio) {
                return Err(format!("missing GPIO{gpio} inventory entry"));
            }
        }
        for signal in Signal::MOTOR {
            if !signals.contains(&signal) {
                return Err(format!("missing motor signal {}", signal.name()));
            }
        }
        let audio_count = Signal::AUDIO
            .iter()
            .filter(|signal| signals.contains(signal))
            .count();
        if audio_count != 0 && audio_count != Signal::AUDIO.len() {
            return Err(
                "audio requires all three signals: audio_bck, audio_lrck, audio_din".into(),
            );
        }
        let mut labels = BTreeSet::new();
        for entry in &self.other_labels {
            if entry.label.trim().is_empty() || entry.description.trim().is_empty() {
                return Err("non-GPIO labels need a label and description".into());
            }
            if !labels.insert(&entry.label) {
                return Err(format!("duplicate non-GPIO label {}", entry.label));
            }
        }
        Ok(())
    }

    pub fn rust_bindings(&self) -> String {
        let mut output = String::from(
            "// Generated from the selected hardware TOML; do not edit.\n\
             use esp_idf_svc::hal::gpio;\n\n",
        );
        for pin in &self.pins {
            if let Some(signal) = pin.signal {
                writeln!(
                    output,
                    "pub type {} = gpio::Gpio{};",
                    signal.type_name(),
                    pin.gpio
                )
                .unwrap();
            }
        }
        for (group, signals) in [
            ("MotorPins", Signal::MOTOR.as_slice()),
            ("AudioPins", Signal::AUDIO.as_slice()),
        ] {
            if !self
                .pins
                .iter()
                .any(|pin| pin.signal.is_some_and(|signal| signals.contains(&signal)))
            {
                continue;
            }
            writeln!(output, "\npub struct {group} {{").unwrap();
            for pin in &self.pins {
                if let Some(signal) = pin.signal.filter(|signal| signals.contains(signal)) {
                    writeln!(output, "    pub {}: {},", signal.name(), signal.type_name()).unwrap();
                }
            }
            writeln!(output, "}}\n\nimpl {group} {{").unwrap();
            output.push_str("    pub fn take(pins: gpio::Pins) -> Self {\n        Self {\n");
            for pin in &self.pins {
                if let Some(signal) = pin.signal.filter(|signal| signals.contains(signal)) {
                    writeln!(
                        output,
                        "            {}: pins.gpio{},",
                        signal.name(),
                        pin.gpio
                    )
                    .unwrap();
                }
            }
            output.push_str("        }\n    }\n}\n");
        }
        output
    }

    fn markdown(&self, source: &str) -> String {
        let mut output = format!(
            "Generated from [`{source}`](../{source}); do not edit these tables.\n\n\
             | GPIO | Firmware signal | Application use | Restrictions / notes |\n\
             | --- | --- | --- | --- |\n",
        );
        for pin in &self.pins {
            let (signal, description) = match pin.signal {
                Some(signal) => (format!("`{}`", signal.name()), cell(&pin.description)),
                None => ("-".into(), "Not assigned by application".into()),
            };
            writeln!(
                output,
                "| {} | {signal} | {description} | {} |",
                pin.gpio,
                cell(&pin.notes)
            )
            .unwrap();
        }
        output.push_str(
            "\n| Non-GPIO label | Meaning / status |\n\
             | --- | --- |\n",
        );
        for entry in &self.other_labels {
            writeln!(
                output,
                "| {} | {} |",
                cell(&entry.label),
                cell(&entry.description)
            )
            .unwrap();
        }
        output
    }

    pub fn update_document(&self, original: &str, source: &str) -> Result<String, String> {
        if original.matches(START).count() != 1 || original.matches(END).count() != 1 {
            return Err("hardware document needs exactly one begin/end marker pair".into());
        }
        let start = original.find(START).unwrap() + START.len();
        let end = original.find(END).unwrap();
        if start > end {
            return Err("hardware document markers are reversed".into());
        }
        Ok(format!(
            "{}\n\n{}\n{}",
            &original[..start],
            self.markdown(source),
            &original[end..]
        ))
    }
}

fn cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = include_str!("../../../hardware.toml");

    fn reassign_head_enable(gpio: u8) -> Hardware {
        let mut hardware = Hardware::parse(SOURCE).unwrap();
        let original = hardware
            .pins
            .iter_mut()
            .find(|pin| pin.signal == Some(Signal::HeadEnable))
            .unwrap();
        original.signal = None;
        let description = std::mem::take(&mut original.description);
        let replacement = hardware
            .pins
            .iter_mut()
            .find(|pin| pin.gpio == gpio)
            .unwrap();
        assert!(replacement.signal.is_none());
        replacement.signal = Some(Signal::HeadEnable);
        replacement.description = description;
        hardware
    }

    #[test]
    fn reassignment_changes_types_selection_and_documentation_together() {
        let initial = Hardware::parse(SOURCE).unwrap();
        let old_gpio = initial
            .pins
            .iter()
            .find(|pin| pin.signal == Some(Signal::HeadEnable))
            .unwrap()
            .gpio;
        let new_gpio = initial
            .pins
            .iter()
            .find(|pin| {
                pin.signal.is_none() && [4, 17, 18, 19, 21, 22, 23, 32, 33].contains(&pin.gpio)
            })
            .unwrap()
            .gpio;
        let hardware = reassign_head_enable(new_gpio);
        hardware.validate().unwrap();
        let rust = hardware.rust_bindings();
        assert!(rust.contains(&format!("pub type HeadEnable = gpio::Gpio{new_gpio};")));
        assert!(rust.contains(&format!("head_enable: pins.gpio{new_gpio},")));
        assert!(!rust.contains(&format!("pins.gpio{old_gpio},")));
        let document = hardware
            .update_document(
                "Introduction\n<!-- hardware:begin -->\nstale\n<!-- hardware:end -->\nEnd",
                "hardware.toml",
            )
            .unwrap();
        assert!(document.contains(&format!("| {new_gpio} | `head_enable` |")));
        assert!(document.starts_with("Introduction\n"));
        assert!(document.ends_with("\nEnd"));
        assert!(!document.contains("stale"));
        assert_eq!(
            hardware
                .update_document(&document, "hardware.toml")
                .unwrap(),
            document
        );
    }

    #[test]
    fn rejects_conflicting_gpio_and_signal_assignments() {
        let duplicate_gpio = SOURCE.replace("gpio = 18", "gpio = 16");
        assert!(Hardware::parse(&duplicate_gpio)
            .unwrap_err()
            .contains("duplicate GPIO16"));
        let duplicate_signal = SOURCE.replace("mouth_enable", "head_enable");
        assert!(Hardware::parse(&duplicate_signal)
            .unwrap_err()
            .contains("duplicate signal head_enable"));
    }

    #[test]
    fn rejects_reserved_and_input_only_motor_outputs() {
        for gpio in [6, 34, 37] {
            assert!(reassign_head_enable(gpio)
                .validate()
                .unwrap_err()
                .contains("reserved for flash or input-only"));
        }
    }

    #[test]
    fn audio_bindings_follow_configuration_without_becoming_motor_pins() {
        let mut hardware = Hardware::parse(SOURCE).unwrap();
        let original = hardware
            .pins
            .iter_mut()
            .find(|pin| pin.signal == Some(Signal::AudioBck))
            .unwrap();
        original.signal = None;
        let description = std::mem::take(&mut original.description);
        let replacement = hardware.pins.iter_mut().find(|pin| pin.gpio == 32).unwrap();
        replacement.signal = Some(Signal::AudioBck);
        replacement.description = description;
        hardware.validate().unwrap();
        let rust = hardware.rust_bindings();
        assert!(rust.contains("pub type AudioBck = gpio::Gpio32;"));
        let (motor, audio) = rust.split_once("pub struct AudioPins").unwrap();
        assert!(!motor.contains("pub audio_bck:"));
        assert!(!motor.contains("audio_bck: pins."));
        assert!(audio.contains("pub audio_bck: AudioBck,"));
        assert!(audio.contains("audio_bck: pins.gpio32,"));
        assert!(!audio.contains("pub head_enable:"));
        assert!(hardware
            .markdown("hardware.toml")
            .contains("| 32 | `audio_bck` |"));
    }

    #[test]
    fn audio_group_is_optional_but_must_be_complete() {
        let mut hardware = Hardware::parse(SOURCE).unwrap();
        let audio_pin = hardware
            .pins
            .iter_mut()
            .find(|pin| pin.signal == Some(Signal::AudioDin))
            .unwrap();
        audio_pin.signal = None;
        audio_pin.description.clear();
        assert!(hardware
            .validate()
            .unwrap_err()
            .contains("all three signals"));
        for pin in &mut hardware.pins {
            if pin
                .signal
                .is_some_and(|signal| Signal::AUDIO.contains(&signal))
            {
                pin.signal = None;
                pin.description.clear();
            }
        }
        hardware.validate().unwrap();
        assert!(!hardware.rust_bindings().contains("pub type Audio"));
    }

    #[test]
    fn rejects_reserved_and_input_only_audio_outputs() {
        for gpio in [6, 34] {
            let mut hardware = Hardware::parse(SOURCE).unwrap();
            let original = hardware
                .pins
                .iter_mut()
                .find(|pin| pin.signal == Some(Signal::AudioDin))
                .unwrap();
            original.signal = None;
            let description = std::mem::take(&mut original.description);
            let replacement = hardware
                .pins
                .iter_mut()
                .find(|pin| pin.gpio == gpio)
                .unwrap();
            replacement.signal = Some(Signal::AudioDin);
            replacement.description = description;
            assert!(hardware
                .validate()
                .unwrap_err()
                .contains("reserved for flash or input-only"));
        }
    }

    #[test]
    fn rejects_missing_invalid_or_misspelled_configuration() {
        for source in [
            SOURCE.replace("gpio = 4\n", "gpio = 20\n"),
            SOURCE.replace("[[pins]]\ngpio = 4\n", ""),
            SOURCE.replace("signal = \"head_enable\"\n", ""),
            SOURCE.replace("signal = \"head_enable\"", "signal = \"head_enabel\""),
            SOURCE.replace("gpio = 4", "gpio = 4\nsingal = \"head_enable\""),
        ] {
            assert!(Hardware::parse(&source).is_err());
        }
    }

    #[test]
    fn rejects_missing_duplicate_and_reversed_document_markers() {
        let hardware = Hardware::parse(SOURCE).unwrap();
        for document in [
            "No markers",
            "<!-- hardware:begin --><!-- hardware:begin --><!-- hardware:end -->",
            "<!-- hardware:end --><!-- hardware:begin -->",
        ] {
            assert!(hardware.update_document(document, "hardware.toml").is_err());
        }
    }

    const S3_SOURCE: &str = include_str!("../../../hardware-esp32s3.toml");

    #[test]
    fn s3_profile_generates_its_own_bindings_and_source_link() {
        let hardware = Hardware::parse(S3_SOURCE).unwrap();
        let rust = hardware.rust_bindings();
        assert!(rust.contains("pub type AudioLrck = gpio::Gpio17;"));
        assert!(rust.contains("mouth_in1: pins.gpio8,"));
        assert!(hardware
            .markdown("hardware-esp32s3.toml")
            .contains("](../hardware-esp32s3.toml)"));
        hardware.validate_target("xtensa-esp32s3-espidf").unwrap();
        assert!(hardware.validate_target("xtensa-esp32-espidf").is_err());
        assert!(Hardware::parse(SOURCE)
            .unwrap()
            .validate_target("xtensa-esp32s3-espidf")
            .is_err());
    }

    #[test]
    fn s3_rejects_memory_usb_boot_console_led_and_input_only_assignments() {
        for gpio in [0, 3, 19, 20, 26, 33, 35, 36, 37, 43, 44, 45, 46, 48] {
            let mut hardware = Hardware::parse(S3_SOURCE).unwrap();
            let original = hardware
                .pins
                .iter_mut()
                .find(|pin| pin.signal == Some(Signal::AudioDin))
                .unwrap();
            original.signal = None;
            let description = std::mem::take(&mut original.description);
            let replacement = hardware
                .pins
                .iter_mut()
                .find(|pin| pin.gpio == gpio)
                .unwrap();
            replacement.signal = Some(Signal::AudioDin);
            replacement.description = description;
            assert!(
                hardware.validate().unwrap_err().contains("cannot use"),
                "GPIO{gpio}"
            );
        }
    }

    #[test]
    fn s3_inventory_and_output_rules_are_not_classic_esp32_rules() {
        assert!(Hardware::parse(&S3_SOURCE.replace("gpio = 21\n", "gpio = 23\n")).is_err());
        let mut hardware = Hardware::parse(S3_SOURCE).unwrap();
        let original = hardware
            .pins
            .iter_mut()
            .find(|pin| pin.signal == Some(Signal::HeadEnable))
            .unwrap();
        original.signal = None;
        let description = std::mem::take(&mut original.description);
        let replacement = hardware.pins.iter_mut().find(|pin| pin.gpio == 38).unwrap();
        replacement.signal = Some(Signal::HeadEnable);
        replacement.description = description;
        hardware.validate().unwrap();
        assert!(hardware
            .rust_bindings()
            .contains("pub type HeadEnable = gpio::Gpio38;"));
    }
}
