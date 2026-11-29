"""Run Cargo with the chip and target specified by the selected hardware TOML."""

import os
from pathlib import Path
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent


def firmware_environment(environ):
    env = dict(environ)
    path = ROOT / env.get("HARDWARE_CONFIG", "hardware.toml")
    with path.open("rb") as source:
        chip = tomllib.load(source)["chip"]
    if chip not in ("esp32", "esp32s3"):
        raise ValueError(f"unsupported hardware chip: {chip}")
    env["HARDWARE_CONFIG"] = str(path.resolve())
    env["MCU"] = chip
    env["CARGO_BUILD_TARGET"] = f"xtensa-{chip}-espidf"
    env.pop("RUSTUP_TOOLCHAIN", None)
    return env


def main():
    if len(sys.argv) < 2:
        raise SystemExit("usage: firmware.py <cargo arguments>")
    try:
        env = firmware_environment(os.environ)
    except (OSError, ValueError, KeyError) as error:
        raise SystemExit(f"Invalid hardware configuration: {error}") from error
    print(f"Hardware: {env['HARDWARE_CONFIG']} ({env['CARGO_BUILD_TARGET']})", flush=True)
    return subprocess.call(
        ["cargo", *sys.argv[1:]], cwd=ROOT / "billy-controller", env=env
    )


if __name__ == "__main__":
    sys.exit(main())
