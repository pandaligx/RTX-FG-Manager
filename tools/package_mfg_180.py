"""Prepare a signed MFG 1.8.x package, matching both DLLs to the same upstream release."""
import argparse
from io import BytesIO
import json
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

from package_optiscaler_nr import PUBLISHER, ROOT, image, sha, verify_signature

SCHEME = "rtx40mfg-1.3.3-hf2"
RELEASES = {
    "1.8.0": (
        "c8a63cc6a20f42398d264d2af706adb47127389059e6ff4f0d64b71511e4189f",
        "faf0047d4cb4f420da9688aef240f3bf6d9c94524c80eeccdb0f85c456eac4c6",
        "55037f6a",
    ),
    "1.8.1": (
        "76c935760981f9870f63d5d0295ae75d4eeb69c97ccc6bdfc32fcdfab414fd1a",
        "4851a6933f039a6048ff4adc04fc360782848dc2b15f94636aa23f09ffa13484",
        "50dc2b12",
    ),
    "1.8.2": (
        "b8cd74e4aed75478e0a93e81e66c26fcb3e4ee22ea4533e3d95df4b2f16c1a35",
        "bb2b1504beccacb3945cfe110db9f31fc6e2536c1556b019b0a451ba1542de9e",
        "68c3df81",
    ),
}
INI = "231ad857af45de96fadd407c33acda6e7f1e23d87de5a9bf8c327ba7ea40e007"
INI_182 = "102157983fde7f48a478a6f16699af6f879533df889ea819d0c465efd63f4cfe"
# Image of the reviewed bilingual build, before the publisher signed it.
LOCALIZED_182 = "6ab8d3547aabe4c616d18fb3efd7faf51d03d8d81795ff4074f87c5288994556"
SL = "8c87c9499461da561edd529aa9bf7831d67d7b94ebb1c1a5ed54ef4934e1ea4c"
SL_FILE = "RTXMFG-Streamline/sl.interposer.dll"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def build(inputs, signed_host, original_host, nightly, source, output, version="1.8.0"):
    mfg_zip, host_sha, host_commit = RELEASES[version]
    release = inputs / f"MFGUnlocker-v{version}.zip"
    require(sha(release.read_bytes()) == mfg_zip, "MFG release digest")
    require(sha(original_host.read_bytes()) == host_sha, "OptiScaler release digest")
    config = (nightly / "OptiScaler.ini").read_bytes()
    localized = version == "1.8.2"
    tag, base = ("20261227", "7e008081") if localized else ("20261219", "b5b4ec1c")
    require(sha(config) == (INI_182 if localized else INI), f"Expected nightly-{tag} INI")
    # Reuse the existing download only if all eleven runtime files still match.
    common = json.loads((ROOT / "rust/assets/mfg-optiscaler-nightly.json").read_bytes())
    libraries = [item for item in common["files"] if item["name"].endswith(".dll")]
    require(len(libraries) == 11, "Unexpected nightly runtime set")
    for item in libraries:
        relative = item["name"]
        data = (nightly / relative).read_bytes()
        require(sha(data) == item["sha256"] and len(data) == item["bytes"], relative)
        verify_signature(nightly / relative, relative)
    signed = inputs / f"MFGUnlocker-v{version}"
    path = signed / "MFGUnlocker.dll"
    host = signed_host.read_bytes()
    plugin = path.read_bytes()
    verify_signature(path, "MFGUnlocker.dll", PUBLISHER)
    verify_signature(signed_host, "OptiScaler.dll", PUBLISHER)
    if localized:
        require(sha(image(host)) == LOCALIZED_182, "Signed bilingual host code mismatch")
    else:
        require(image(host) == image(original_host.read_bytes()), "Signed host code mismatch")
    notices = [
        f"MFG Unlocker v{version}\nhttps://github.com/dashdogy/MFG-Unlocker/tree/v{version}",
        (source / "LICENSE").read_text(encoding="utf-8-sig"),
        (source / "NOTICE.md").read_text(encoding="utf-8-sig"),
        f"OptiScaler 10, {base} + {host_commit}, GPL-3.0\n"
        f"https://github.com/dashdogy/OptiScaler/tree/mfgunlocker-v{version}\n"
        f"https://github.com/optiscaler/OptiScaler-nightly/releases/tag/nightly-{tag}",
        (ROOT / "packaging/optiscaler-menu-zh-CN/LICENSE.upstream").read_text(encoding="utf-8-sig"),
    ]
    if localized:
        notices.extend([
            "English and Simplified Chinese menu, modified by RTX-FG-Manager.\n"
            "Corresponding modifications and build instructions:\n"
            "https://github.com/pandaligx/RTX-FG-Manager/tree/v4.3.65/packaging/optiscaler-menu-zh-CN",
            (ROOT / "packaging/optiscaler-menu-zh-CN/OFL-Noto.txt").read_text(encoding="utf-8-sig"),
        ])
    with ZipFile(release) as original:
        require(image(plugin) == image(original.read("MFGUnlocker.dll")), "Signed MFG code mismatch")
        key = "Only for games without DLSS/" + SL_FILE
        sl = original.read(key)
        require(sha(sl) == SL and sl == (signed/key).read_bytes(), "MFG interposer mismatch")
        verify_signature(signed / key, key)
        for name in original.namelist():
            if name.endswith((".txt", ".md")):
                notices.append(name + "\n" + original.read(name).decode("utf-8-sig"))
    files = {
        "version.dll": plugin,
        "OptiScaler.dll": host,
        "OptiScaler.ini": config,
        SL_FILE: sl,
        "RTXMFG-Universal.json": (json.dumps(dict(dlssgPreset=0, dynamicTargetFrameRate=0,
                                      followGame=True, mode="follow", multiplier=2), indent=2) + "\n").encode(),
        "MFG-Unlocker-NOTICES.txt": "\n\n".join(notices).encode(),
    }
    prefix = f"mfg-unlocker-{version}-universal-" + sha(plugin)[:12]
    buffer = BytesIO()
    with ZipFile(buffer, "w") as bundle:
        for name, raw in sorted(files.items()):
            bundle.writestr(ZipInfo(prefix + "/" + name, (2026, 1, 1, 0, 0, 0)), raw, compress_type=ZIP_DEFLATED)
    data = buffer.getvalue()
    digest = sha(data)
    name = f"mfg-unlocker-{version}-complete-{digest[:12]}.zip"
    label = f"MFG Unlocker · {version}"
    entry = dict(archive=name, archive_prefix=prefix, backends=["rtx40mfg"], bytes=len(data),
                 component=False, files=[dict(name=n, bytes=len(raw), sha256=sha(raw)) for n, raw in files.items()],
                 id=prefix, label=label, labels={k:label for k in ("en","ja","ko","ru","zh")},
                 proxy="version.dll", scheme_id=SCHEME, sha256=digest,
                 upstream_version=version, version=version, urls={
                     k:url.rsplit("/",1)[0]+"/"+name for k,url in common["urls"].items()})
    output.mkdir(parents=True, exist_ok=True)
    (output / name).write_bytes(data)
    (output / f"mfg-{version}.json").write_text(json.dumps(entry,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
    print(name, digest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", choices=RELEASES, default="1.8.0")
    for key in ("inputs", "signed_host", "original_host", "nightly", "source", "output"):
        parser.add_argument(key, type=Path)
    build(**vars(parser.parse_args()))
