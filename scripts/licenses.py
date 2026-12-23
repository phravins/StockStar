"""Prints the licenses of all packages that are part of the program.

The licenses ask for this when the program is passed on.
"""

import json
import pathlib
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "copyright", "unlicense")


def main():
    command = ["cargo", "metadata", "--format-version", "1", "--locked"]
    data = json.loads(subprocess.run(command, check=True, capture_output=True).stdout)
    members = set(data["workspace_members"])
    print("StockStar contains the packages below. Each one has its own license.\n")
    font = pathlib.Path("crates/stockstar-export/fonts/LICENSE.txt")
    show("IBM Plex Sans (font)", "OFL-1.1", [font])
    for package in sorted(data["packages"], key=lambda p: (p["name"], p["version"])):
        if package["id"] in members:
            continue
        folder = pathlib.Path(package["manifest_path"]).parent
        files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(NAMES)]
        show(f"{package['name']} {package['version']}", package["license"] or "see below", files)


def show(name, license, files):
    print("=" * 78)
    print(f"{name}\nLicense: {license}\n")
    for file in files:
        print(file.read_text(encoding="utf-8", errors="replace").strip(), "\n")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    main()
