#!/usr/bin/env python3
"""Prints the license texts of the libraries in the app. Their licenses require these notices."""
import json
import pathlib
import subprocess
import sys

target = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].split()[0]
data = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", target]))
packages = {package["id"]: package for package in data["packages"]}
nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
app = next(p["id"] for p in packages.values() if p["name"] == "rowbook")

# Only the normal dependencies are in the program, not the tools for tests and builds.
used, todo = set(), [app]
while todo:
    node = todo.pop()
    if node in used:
        continue
    used.add(node)
    todo += [d["pkg"] for d in nodes[node]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

# Some packages do not contain the text of their license. Then print the authors, and the common
# text at the end.
missing = []
mit = None
for package in sorted((packages[i] for i in used), key=lambda p: (p["name"], p["version"])):
    if package["source"] is None:
        continue
    folder = pathlib.Path(package["manifest_path"]).parent
    names = ("license", "licence", "copying", "notice", "unlicense")
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(names))
    license = package["license"] or "see the text"
    if not files:
        missing.append(f"{package['name']} ({license})")
    print("=" * 80, f"{package['name']} {package['version']}: {license}", package["repository"] or "", sep="\n")
    if not files and package["authors"]:
        print("Authors:", ", ".join(package["authors"]))
    for file in files:
        text = file.read_text(errors="replace")
        if license == "MIT" and "Permission is hereby granted" in text:
            mit = mit or text[text.index("Permission is hereby granted"):].strip()
        print("", file.read_text(errors="replace").strip(), sep="\n")
apache = pathlib.Path(__file__).resolve().parent.parent / "LICENSE"
print("=" * 80, "Text of the MIT license, for the packages without a file:", "", mit, sep="\n")
print("=" * 80, "Text of the Apache-2.0 license:", "", apache.read_text().strip(), sep="\n")
print(f"{len(used)} packages. No license file: {', '.join(missing) or 'none'}", file=sys.stderr)
