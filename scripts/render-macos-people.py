#!/usr/bin/env python3
"""Render synthetic native SwiftUI views without showing windows or using live data."""

import argparse
import pathlib
import subprocess

ROOT = pathlib.Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "target/macos-people"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--output", type=pathlib.Path, default=OUTPUT / "design/after")
args = parser.parse_args()
OUTPUT.mkdir(parents=True, exist_ok=True)
sources = [
    *sorted((ROOT / "macos/Shared").glob("*.swift")),
    *sorted((ROOT / "macos/People/Shared").glob("*.swift")),
    *[ROOT / "macos/People" / source for source in (
        "Host/PeopleWorker.swift", "Host/PeopleDependencies.swift", "Host/PeopleModel.swift",
        "Host/PeopleAuthentication.swift",
        "Host/EdgeAuth.swift", "Host/EdgeCDP.swift",
        "Host/PeopleView.swift", "Host/PersonaDetailsView.swift",
        "Host/FileTypeIcon.swift", "Host/ProfileTabs.swift",
        "Widget/PeopleWidget.swift", "Tests/PersonaFixtures.swift", "Tests/PhotoFixtures.swift", "Tests/RenderPreviews.swift",
    )],
]
binary = OUTPUT / "RenderPreviews"
subprocess.run(
    ["xcrun", "swiftc", "-O", "-parse-as-library", "-DPEOPLE_TESTS", "-target",
     "arm64-apple-macos14.0", *map(str, sources), "-o", str(binary)], check=True,
)
subprocess.run([str(binary), str(args.output.resolve())], timeout=120, check=True)
print(f"Native synthetic previews: {args.output.resolve()}")
