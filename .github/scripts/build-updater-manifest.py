"""Build latest.json from the complete set of signed assets for one release."""

import argparse
import base64
import json
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import quote


def build_manifest(release, config, directory, repository):
    version = config["version"]
    tag = f"v{version}"
    if release["tag_name"] != tag:
        raise ValueError(f"Expected release {tag}, got {release['tag_name']}")

    assets = {item["name"]: item for item in release["assets"]}
    name = config["productName"]
    bundles = {
        f"{name}_aarch64.app.tar.gz": ("darwin-aarch64", "darwin-aarch64-app"),
        f"{name}_x64.app.tar.gz": ("darwin-x86_64", "darwin-x86_64-app"),
        f"{name}_{version}_amd64.AppImage": ("linux-x86_64", "linux-x86_64-appimage"),
        f"{name}_{version}_amd64.deb": ("linux-x86_64-deb",),
        f"{name}-{version}-1.x86_64.rpm": ("linux-x86_64-rpm",),
        f"{name}_{version}_x64-setup.exe": ("windows-x86_64", "windows-x86_64-nsis"),
        f"{name}_{version}_x64_en-US.msi": ("windows-x86_64-msi",),
    }
    public_key = base64.b64decode(config["plugins"]["updater"]["pubkey"]).decode()
    platforms = {}
    with tempfile.TemporaryDirectory() as scratch:
        key_path = Path(scratch) / "updater.pub"
        key_path.write_text(public_key)
        signature_path = Path(scratch) / "bundle.minisig"
        for filename, targets in bundles.items():
            for required in (filename, f"{filename}.sig"):
                asset = assets.get(required)
                if not asset or asset["state"] != "uploaded" or asset["size"] <= 0:
                    raise ValueError(f"Missing or incomplete release asset: {required}")
                if (directory / required).stat().st_size != asset["size"]:
                    raise ValueError(f"Downloaded asset size mismatch: {required}")
            signature = (directory / f"{filename}.sig").read_text().strip()
            signature_path.write_bytes(base64.b64decode(signature, validate=True))
            subprocess.run(
                ["minisign", "-V", "-q", "-p", key_path, "-m", directory / filename, "-x", signature_path],
                check=True,
            )
            for target in targets:
                platforms[target] = {
                    "url": f"https://github.com/{repository}/releases/download/{tag}/{quote(filename)}",
                    "signature": signature,
                }
    return {
        "version": version,
        "pub_date": release["published_at"] or release["created_at"],
        "notes": release["body"] or "",
        "platforms": platforms,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path, help="GitHub release API JSON")
    parser.add_argument("assets", type=Path, help="Directory containing the downloaded bundles and signatures")
    parser.add_argument("output", type=Path)
    parser.add_argument("--repository", required=True, help="GitHub owner/repository")
    args = parser.parse_args()
    config_file = Path(__file__).resolve().parents[2] / "apps/desktop/src-tauri/tauri.conf.json"
    manifest = build_manifest(json.loads(args.release.read_text()), json.loads(config_file.read_text()),
                              args.assets, args.repository)
    args.output.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
