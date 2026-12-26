"""Package the bilingual MFG OptiScaler host without repackaging the nightly or NVIDIA DLLs."""
import argparse
import hashlib
import json
from pathlib import Path
import zipfile


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("dll", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("mfg_license", type=Path)
    parser.add_argument("--version", choices=("1.7.3", "1.8.0", "1.8.1"), default="1.7.3",
                        help="MFG Unlocker version, not the OptiScaler file version")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    assets = root / "packaging/optiscaler-menu-zh-CN"
    dll = args.dll.read_bytes()
    if dll[:2] != b"MZ":
        parser.error("Expected the locally built OptiScaler.dll")
    args.output.mkdir(parents=True, exist_ok=True)
    from io import BytesIO
    stream = BytesIO()
    with zipfile.ZipFile(stream, "w") as bundle:
        for name, data in [
            ("host/OptiScaler.dll", dll),
            ("licenses/GPL.txt", (assets / "LICENSE.upstream").read_bytes()),
            ("licenses/font-OFL.txt", (assets / "OFL-Noto.txt").read_bytes()),
            ("licenses/MFG.txt", args.mfg_license.read_bytes()),
        ]:
            bundle.writestr(zipfile.ZipInfo(name), data, compress_type=zipfile.ZIP_DEFLATED)
    data = stream.getvalue()
    digest = hashlib.sha256(data).hexdigest()
    package_id = f"mfg-optiscaler-menu-{args.version}"
    name = f"{package_id}-{digest[:12]}.zip"
    (args.output / name).write_bytes(data)
    manifest = json.loads((root / "rust/assets/mfg-optiscaler-nightly.json").read_text(encoding="utf-8"))
    manifest.update(id=package_id, label="OptiScaler 双语菜单", archive=name,
                    archive_prefix="host", bytes=len(data), sha256=digest,
                    files=[dict(name="OptiScaler.dll", bytes=len(dll), sha256=hashlib.sha256(dll).hexdigest())])
    manifest["urls"] = {key: url.rsplit("/", 1)[0] + "/" + name for key, url in manifest["urls"].items()}
    args.manifest.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
