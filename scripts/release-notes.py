#!/usr/bin/env python3
"""Prints the section of one version from CHANGELOG.md.

Usage: scripts/release-notes.py <version>

It fails if Cargo.toml has a different version, or if the section is missing or empty.
"""
import pathlib
import re
import sys
import tomllib

root = pathlib.Path(__file__).resolve().parent.parent


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    version = sys.argv[1]
    cargo = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    if version != cargo:
        sys.exit(f"Cargo.toml has the version {cargo}, not {version}.")
    text = (root / "CHANGELOG.md").read_text()
    heading = rf"^## \[{re.escape(version)}\] - \d{{4}}-\d\d-\d\d$\n"
    # The section ends at the next version, or at the links at the end of the file.
    found = re.search(heading + r"(.*?)(?=^## |^\[[^\]]+\]: |\Z)", text, re.M | re.S)
    if not found or not found[1].strip():
        sys.exit(f"CHANGELOG.md has no section for {version} with a date and text.")
    print(found[1].strip())


main()
