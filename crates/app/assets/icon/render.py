"""Render the FM Studio icon to crates/app/assets/fm-studio.{ico,icns,png}.

Run from the repo root:

    uv run --with resvg-py==0.5.0 --with pillow==13.0.0 python crates/app/assets/icon/render.py

The icon is a master SVG (`<stem>.svg`, 256 viewBox) plus optional hand-tuned
small drawings `<stem>-<n>.svg`, each on its own n x n pixel grid. A size s renders
from the variant with n == s, else the smallest variant with n > s, else the master.
The .icns renders from `<stem>-macos.svg`, which places the tile on Apple's 824/1024 grid.
"""

import io
import struct
from pathlib import Path

import resvg_py
from PIL import Image

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[3]
MASTER = ROOT / "fm-studio.svg"
MACOS = ROOT / "fm-studio-macos.svg"
ICO = ROOT.parent / "fm-studio.ico"
ICNS = ROOT.parent / "fm-studio.icns"
PNG = ROOT.parent / "fm-studio.png"

ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
ICNS_SIZES = [32, 64, 128, 256, 512, 1024]
PNG_SIZE = 512


def variants(master: Path) -> dict[int, Path]:
    found = {}
    for p in master.parent.glob(f"{master.stem}-*.svg"):
        tail = p.stem[len(master.stem) + 1 :]
        if tail.isdigit():
            found[int(tail)] = p
    return found


def source_for(master: Path, size: int) -> Path:
    vs = variants(master)
    if size in vs:
        return vs[size]
    larger = sorted(n for n in vs if n > size)
    return vs[larger[0]] if larger else master


def render(master: Path, size: int) -> Image.Image:
    svg = source_for(master, size).read_text(encoding="utf-8")
    png = resvg_py.svg_to_bytes(svg_string=svg, width=size, height=size)
    img = Image.open(io.BytesIO(png)).convert("RGBA")
    assert img.size == (size, size), (master, size, img.size)
    return img


def bmp_entry(img: Image.Image) -> bytes:
    """32-bit BGRA DIB with doubled height and a 1-bit AND mask, bottom-up."""
    w, h = img.size
    px = img.load()
    xor = bytearray()
    for y in range(h - 1, -1, -1):
        for x in range(w):
            r, g, b, a = px[x, y]
            xor += bytes((b, g, r, a))
    mask_stride = ((w + 31) // 32) * 4
    mask = bytearray()
    for y in range(h - 1, -1, -1):
        row = bytearray(mask_stride)
        for x in range(w):
            if px[x, y][3] == 0:
                row[x // 8] |= 0x80 >> (x % 8)
        mask += row
    header = struct.pack(
        "<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, len(xor) + len(mask), 0, 0, 0, 0
    )
    return header + bytes(xor) + bytes(mask)


def png_entry(img: Image.Image) -> bytes:
    buf = io.BytesIO()
    img.save(buf, format="PNG", optimize=True)
    return buf.getvalue()


def write_ico(master: Path, out: Path) -> None:
    blobs = []
    for s in ICO_SIZES:
        img = render(master, s)
        blobs.append((s, png_entry(img) if s >= 256 else bmp_entry(img)))
    offset = 6 + 16 * len(blobs)
    head = struct.pack("<HHH", 0, 1, len(blobs))
    entries = b""
    for s, data in blobs:
        dim = 0 if s >= 256 else s
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(head + entries + b"".join(d for _, d in blobs))


def write_icns(master: Path, out: Path) -> None:
    top, *rest = (render(master, s) for s in reversed(ICNS_SIZES))
    top.save(out, format="ICNS", append_images=rest)


def write_png(master: Path, out: Path) -> None:
    render(master, PNG_SIZE).save(out, format="PNG", optimize=True)


def main() -> None:
    write_ico(MASTER, ICO)
    print("ico", ICO.relative_to(REPO))
    write_icns(MACOS, ICNS)
    print("icns", ICNS.relative_to(REPO))
    write_png(MASTER, PNG)
    print("png", PNG.relative_to(REPO))


if __name__ == "__main__":
    main()
