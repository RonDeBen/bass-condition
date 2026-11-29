import tempfile
from pathlib import Path
import unittest

from firmware import firmware_environment


class FirmwareSelectionTests(unittest.TestCase):
    def test_profile_selects_chip_target_and_ignores_inherited_toolchain(self):
        for profile, chip in [
            ("hardware.toml", "esp32"),
            ("hardware-esp32s3.toml", "esp32s3"),
        ]:
            with self.subTest(profile=profile):
                env = firmware_environment({
                    "HARDWARE_CONFIG": profile,
                    "MCU": "wrong",
                    "CARGO_BUILD_TARGET": "wrong",
                    "RUSTUP_TOOLCHAIN": "stable",
                })
                self.assertEqual(env["MCU"], chip)
                self.assertEqual(env["CARGO_BUILD_TARGET"], f"xtensa-{chip}-espidf")
                self.assertTrue(Path(env["HARDWARE_CONFIG"]).is_absolute())
                self.assertNotIn("RUSTUP_TOOLCHAIN", env)

    def test_default_preserves_classic_board(self):
        self.assertEqual(firmware_environment({})["MCU"], "esp32")

    def test_invalid_profile_fails_instead_of_falling_back(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "hardware.toml"
            for source in ['chip = "esp32c3"', 'chip = [', 'other = "esp32"']:
                path.write_text(source)
                with self.assertRaises((ValueError, KeyError)):
                    firmware_environment({"HARDWARE_CONFIG": str(path)})
            path.unlink()
            with self.assertRaises(FileNotFoundError):
                firmware_environment({"HARDWARE_CONFIG": str(path)})


if __name__ == "__main__":
    unittest.main()
