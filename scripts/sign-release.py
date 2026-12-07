#!/usr/bin/env python3
"""Signs the release assets for the in-app updater and writes latest.json.

    sign-release.py --dir assets --tag v2.2.0 [--notes-file notes.txt]

Signs every installer and AppImage found in --dir with minisign (the trusted
comment is "file:<asset name>") and writes next to each one <asset>.sig, the
base64 of the whole .minisig file on a single line. Then writes latest.json
with one entry per platform. The secret key is the text of a minisign key file,
read from the UPDATER_SIGNING_KEY environment variable or from --key-file.
Every signature is checked with the public key before anything is written.
"""
import argparse
import base64
import datetime
import json
import os
import pathlib
import subprocess
import sys
import tempfile

PUBLIC_KEY = "RWROb25xhv8FMqFQ3XbSNwgGNJ//FwJXGGPT+tcamcNGNLDTaYBXEzf2"

# updater platform key -> asset name template
PLATFORMS = {
    "windows-x86_64": "FFXIV-Timeline_{v}_x64-setup.exe",
    "windows-aarch64": "FFXIV-Timeline_{v}_arm64-setup.exe",
    "linux-x86_64": "FFXIV-Timeline_{v}_x86_64.AppImage",
    "linux-aarch64": "FFXIV-Timeline_{v}_aarch64.AppImage",
}


def run(*cmd):
    done = subprocess.run(cmd, capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"{cmd[0]} failed ({done.returncode}): {done.stderr.strip()}")
    return done


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", required=True, type=pathlib.Path)
    ap.add_argument("--tag", required=True)
    ap.add_argument("--notes-file", type=pathlib.Path)
    ap.add_argument("--repo", default="david-dorner/ffxiv-timeline-reborn")
    ap.add_argument("--key-file", type=pathlib.Path)
    ap.add_argument("--public-key", default=PUBLIC_KEY)
    ap.add_argument("--minisign", default="minisign")
    ap.add_argument("--allow-missing", action="store_true",
                    help="skip platforms whose asset is absent (local tests only)")
    a = ap.parse_args()

    if not a.tag.startswith("v") or a.tag.count(".") < 2:
        sys.exit(f"The tag '{a.tag}' is not of the form vMAJOR.MINOR.PATCH.")
    version = a.tag[1:]

    key_text = os.environ.get("UPDATER_SIGNING_KEY")
    if not key_text and not a.key_file:
        sys.exit("No signing key: set UPDATER_SIGNING_KEY or pass --key-file.")

    tmp = None
    try:
        if key_text:
            fd, tmp = tempfile.mkstemp()
            with os.fdopen(fd, "w", encoding="utf-8") as f:
                f.write(key_text.strip() + "\n")
            key_path = tmp
        else:
            key_path = str(a.key_file)

        platforms = {}
        for key, template in PLATFORMS.items():
            name = template.format(v=version)
            asset = a.dir / name
            if not asset.is_file():
                if a.allow_missing:
                    continue
                sys.exit(f"Missing release asset {name}.")
            minisig = a.dir / f"{name}.minisig"
            minisig.unlink(missing_ok=True)
            # The key has no password, so there is no prompt.
            run(a.minisign, "-S", "-s", key_path, "-x", str(minisig), "-m", str(asset),
                "-t", f"file:{name}")
            verify = subprocess.run(
                [a.minisign, "-V", "-P", a.public_key, "-x", str(minisig), "-m", str(asset)],
                capture_output=True, text=True)
            if verify.returncode != 0:
                sys.exit(f"The signature of {name} does not verify with the public key: "
                         "the signing key is not the one the app trusts.")
            sig = base64.b64encode(minisig.read_bytes()).decode("ascii")
            minisig.unlink()
            (a.dir / f"{name}.sig").write_text(sig, encoding="utf-8")
            platforms[key] = {
                "signature": sig,
                "url": f"https://github.com/{a.repo}/releases/download/{a.tag}/{name}",
            }
            print(f"Signed {name}")
    finally:
        if tmp:
            os.unlink(tmp)

    notes = ""
    if a.notes_file and a.notes_file.is_file():
        notes = a.notes_file.read_text(encoding="utf-8").strip()
    manifest = {
        "version": version,
        "notes": notes,
        "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": platforms,
    }
    (a.dir / "latest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    print(f"Wrote {a.dir / 'latest.json'}")


if __name__ == "__main__":
    main()
