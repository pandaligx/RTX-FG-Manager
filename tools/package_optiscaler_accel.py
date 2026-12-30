"""Verify and repack the optional Windows OptiScaler SR + RR extension, locally only."""
import argparse
import json
from pathlib import Path
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from package_optiscaler_nr import PUBLISHER, ROOT, SCHEME, VERSION, image, sha, verify_signature

ARCHIVE_SHA = 'f069caaa7cf796c4f83a4f21c41dffc1fae89949a987acb833909d47f6dda298'
BASE = 'OptiScaler/dlssg_sm86/'
NAMES = ['sr/nvngx_dlss.dll', 'sr/sr_kernels.dll', 'rr/nvngx_dlssd.dll', 'rr/rr_kernels.dll']


def main():
    parser = argparse.ArgumentParser()
    for name in ['upstream', 'signed', 'output']:
        parser.add_argument(name, type=Path)
    parser.add_argument('--catalog', type=Path, default=ROOT/'rust/cloud-catalog.json')
    parser.add_argument('--manifest', type=Path, default=ROOT/'rust/assets/optiscaler-sr-rr.json')
    args = parser.parse_args()
    if VERSION != '0.10.19' or sha(args.upstream.read_bytes()) != ARCHIVE_SHA:
        raise ValueError('Unsupported add-on version or archive')
    catalog = json.loads(args.catalog.read_bytes())
    base = next(p for p in catalog['packages'] if p['scheme_id'] == SCHEME and p['version'] == VERSION)
    args.output.mkdir(parents=True, exist_ok=True)
    files = []
    with tempfile.TemporaryDirectory(dir=args.output) as scratch, ZipFile(args.upstream) as original:
        staged = Path(scratch)/'accel.zip'
        with ZipFile(staged, 'w') as archive:
            for rel in NAMES:
                name = BASE + 'dlssg_sm86/' + rel
                data = original.read(name)
                leaf = Path(rel).name
                if leaf.endswith('_kernels.dll'):
                    path = args.signed/name
                    signed = path.read_bytes()
                    if signed == data or image(signed) != image(data):
                        raise ValueError(f'Signed image mismatch: {name}')
                    verify_signature(path, name, PUBLISHER)
                    data = signed
                else:
                    path = Path(scratch)/leaf
                    path.write_bytes(data)
                    verify_signature(path, name)
                files.append(dict(name=leaf, bytes=len(data), sha256=sha(data)))
                archive.writestr(ZipInfo(leaf, (2026, 1, 1, 0, 0, 0)), data, compress_type=ZIP_DEFLATED)
            # Keep upstream notices in the download, never write them as game settings.
            for leaf in ['LICENSE.md', 'THIRD_PARTY_NOTICES.txt', 'SR-RR-ADDON.txt']:
                data = original.read(BASE + leaf)
                files.append(dict(name=leaf, bytes=len(data), sha256=sha(data)))
                archive.writestr(ZipInfo(leaf, (2026, 1, 1, 0, 0, 0)), data, compress_type=ZIP_DEFLATED)
        digest = sha(staged.read_bytes())
        name = f'optiscaler-nr-{VERSION}-sr-rr-{digest[:12]}.zip'
        package = dict(kind='optiscaler-srrr', version=VERSION, bytes=staged.stat().st_size, sha256=digest,
                       urls=[base['urls'][k].rsplit('/', 1)[0] + '/' + name for k in ('domestic', 'github')],
                       files=files)
        staged.replace(args.output/name)
    args.manifest.write_bytes((json.dumps(package, indent=2)+'\n').encode())
    print(name, digest, package['bytes'])


if __name__ == '__main__':
    main()
