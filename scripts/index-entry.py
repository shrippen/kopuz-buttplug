#!/usr/bin/env python3
"""Print this plugin's entry for the kopuz marketplace index.

The entry repeats what the manifest asks for, so kopuz can show it before
installing and refuse a manifest that asks for more. Run after a release:

    scripts/index-entry.py kopuz-plugin.toml plugin.wasm v0.1.0 shrippen/kopuz-buttplug
"""

import hashlib
import json
import sys
import tomllib

RELEASES = "https://github.com/{repo}/releases/download/{tag}/{name}"
AUTHOR = "shrippen"


def sha256(path: str) -> str:
    with open(path, "rb") as held:
        return hashlib.sha256(held.read()).hexdigest()


def download(repo: str, tag: str, path: str, name: str) -> dict:
    url = RELEASES.format(repo=repo, tag=tag, name=name)
    return {"url": url, "sha256": sha256(path)}


def entry(manifest_path: str, wasm_path: str, tag: str, repo: str) -> dict:
    with open(manifest_path, "rb") as held:
        manifest = tomllib.load(held)
    permissions = manifest.get("permissions", {})

    listed = {
        "id": manifest["id"],
        "name": manifest["name"],
        "version": manifest["version"],
        "api": manifest["api"],
        "description": manifest.get("description", ""),
        "author": AUTHOR,
        "homepage": f"https://github.com/{repo}",
        "services": [],
        "network": permissions.get("network", []),
        "integration": "integration" in manifest,
    }
    # Only the grants it asks for, as the index's defaults mean "none".
    for grant in ("playback", "library", "audio", "storage"):
        if grant in permissions:
            listed[grant] = permissions[grant]

    listed["manifest"] = download(repo, tag, manifest_path, "kopuz-plugin.toml")
    listed["component"] = download(repo, tag, wasm_path, "plugin.wasm")
    return listed


def main() -> None:
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    tag = sys.argv[3]
    with open(sys.argv[1], "rb") as held:
        version = tomllib.load(held)["version"]
    if tag != f"v{version}":
        sys.exit(f"tag {tag} does not match the manifest's version {version}")
    json.dump(entry(*sys.argv[1:]), sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    main()
