"""Compile a fixed, validated translation table and a small embedded CJK font."""
import argparse
import hashlib
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
MFG_CATALOG_DIGESTS = {
    "6505f0e61c6119e50569bb252a738eb6562f7bc4b1da0a916a782599771a1fa7",  # 1.7.3
    "0f200d170e75119206f353d784b0bda011b8b7a64bca547f68229fef84e44c46",  # 1.8.0
    "82d26e3b7ddada52d3d3b5863b5eb74d09eddf6aa624e40277318507b19b640c",  # 1.8.1
    "51c756fd91d30e8fbd3ac9693f558b0fb9447b6e34c2c64085672dcbf77ec3dd",  # 1.8.2
}
PRINTF = re.compile(r"%(?:%|[-+ #0']*(?:\*|\d+)?(?:\.(?:\*|\d+))?(?:hh|ll|I64|I32|[hjltzL])?[diouxXfFeEgGaAcspn])")
ESCAPES = {"n": "\n", "r": "\r", "t": "\t", "s": " ", "=": "=", "\\": "\\"}

def unescape(text):
    return re.sub(r"\\([nrts=\\])", lambda m: ESCAPES[m[1]], text)

def load_table():
    table = {}
    for line in (ROOT / "upstream-zh-CN.txt").read_text(encoding="utf-8-sig").splitlines():
        if not line.strip() or line.lstrip().startswith((";", "#")):
            continue
        fields = re.split(r"(?<!\\)=", line, maxsplit=1)
        if len(fields) == 2:
            key, value = [unescape(x.strip()) for x in fields]
            table[key] = value
    for line in (ROOT / "overlay.tsv").read_text(encoding="utf-8-sig").splitlines():
        key, value = line.split("\t")
        table[unescape(key)] = unescape(value)
    for key, value in table.items():
        if not key or not value or "\0" in key + value:
            raise ValueError(f"Empty key/value or NUL: {key!r}")
        if "%n" in value:
            raise ValueError(f"Unsafe printf conversion: {key!r}")
    return table

def main():
    from fontTools import subset
    from fontTools.ttLib import TTFont
    p = argparse.ArgumentParser()
    p.add_argument("font", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--mfg-catalog", type=Path, help="Pinned MFG Unlocker zh-CN.po (1.7.3 or 1.8.0–1.8.2)")
    args = p.parse_args()
    font_sha = hashlib.sha256(args.font.read_bytes()).hexdigest()
    if font_sha != "2c76254f6fc379fddfce0a7e84fb5385bb135d3e399294f6eeb6680d0365b74b":
        p.error("Use the pinned Noto Sans CJK SC Regular font")
    args.out.mkdir(parents=True, exist_ok=True)
    table = load_table()
    if args.mfg_catalog:
        catalog = args.mfg_catalog.read_text(encoding="utf-8-sig")
        digest = hashlib.sha256(catalog.replace("\r\n", "\n").encode()).hexdigest()
        if digest not in MFG_CATALOG_DIGESTS:
            p.error("Use a pinned MFG Unlocker Simplified Chinese catalog")
        for block in catalog.split("\n\n"):
            fields = {}
            field = None
            for line in block.splitlines():
                if line.startswith(("msgid ", "msgstr ")):
                    field, literal = line.split(" ", 1)
                    fields[field] = json.loads(literal)
                elif field and line.startswith('"'):
                    fields[field] += json.loads(line)
            if fields.get("msgid") and fields.get("msgstr"):
                table[fields["msgid"]] = fields["msgstr"]
        for line in (ROOT / "mfg-overlay.tsv").read_text(encoding="utf-8").splitlines():
            key, value = line.split("\t")
            table[unescape(key)] = unescape(value)
    literal = lambda s: json.dumps(s, ensure_ascii=False)
    def safe_format(k, v):
        return PRINTF.findall(k) == PRINTF.findall(v) and '%' not in PRINTF.sub('',v)
    lines = [f"    {{{literal(k)}, {literal(v)}, {str(safe_format(k,v)).lower()}}}," for k,v in sorted(table.items())]
    (args.out / "MenuZhEntries.inc").write_text("\n".join(lines)+"\n", encoding="utf-8-sig")
    points = {ord(ch) for s in table.values() for ch in s if ord(ch) >= 0x100}
    if args.mfg_catalog:
        points.update(map(ord, "简体中文"))
    else:
        # Preset names come from players and cannot be enumerated in the dictionary.
        for lead in range(0xb0, 0xf8):
            for trail in range(0xa1, 0xff):
                points.update(map(ord, bytes([lead, trail]).decode('gb2312', errors='ignore')))
        patch = (ROOT/'optiscaler-0.10.16.patch').read_text(encoding='utf-8')
        points.update(ord(ch) for line in patch.splitlines() if line.startswith('+')
                      for ch in line if 0x100 <= ord(ch) < 0xfeff)
    points = sorted(points)
    font = TTFont(args.font, recalcTimestamp=False)
    missing = set(points).difference(font.getBestCmap())
    if missing:
        raise ValueError(f"Font lacks {sorted(missing)}")
    worker = subset.Subsetter()
    worker.populate(unicodes=points)
    worker.subset(font)
    for item in font["name"].names:
        if item.nameID in (1, 3, 4, 6, 16):
            item.string = "RTXManagerMenuSC".encode(item.getEncoding())
    if "CFF " in font:
        top = font["CFF "].cff
        top.fontNames[0] = "RTXManagerMenuSC"
        top.topDictIndex[0].FullName = "RTXManagerMenuSC"
        top.topDictIndex[0].FamilyName = "RTXManagerMenuSC"
    import io
    stream = io.BytesIO()
    font.save(stream)
    data = stream.getvalue()
    ranges = []
    for x in points:
        if ranges and x == ranges[-1]+1: ranges[-1] = x
        else: ranges += [x,x]
    with (args.out / "MenuZhFont.h").open("w",encoding="ascii") as out:
        out.write("#pragma once\nstatic constexpr unsigned short kMenuGlyphs[] = {")
        out.write(",".join(map(str,ranges))+",0};\nstatic const unsigned char kMenuFont[] = {\n")
        for i in range(0,len(data),24): out.write(",".join(map(str,data[i:i+24]))+",\n")
        out.write("};\n")
    print(f"{len(table)} entries, {len(points)} glyphs, {len(data)} font bytes; source font SHA-256 {hashlib.sha256(args.font.read_bytes()).hexdigest()}")

if __name__ == "__main__":
    main()
