"""Render the FM Studio icon: candidate previews, the chosen icon's preview, and the .ico.

Run from the repo root:

    uv run --with resvg-py==0.5.0 --with pillow==13.0.0 python docs/icon/render.py

Each design is a master SVG (`<stem>.svg`, 256 viewBox) plus optional hand-tuned
small drawings `<stem>-<n>.svg`, each on its own n x n pixel grid. A size s renders
from the variant with n == s, else the smallest variant with n > s, else the master.
"""

import io
import struct
from pathlib import Path

import resvg_py
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parent.parent
CANDIDATES = ROOT / "candidates"
MASTER = ROOT / "fm-studio.svg"
ICO = REPO / "crates" / "app" / "assets" / "fm-studio.ico"

ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
PREVIEW_SIZES = [256, 64, 32, 24, 16]
ENLARGED = [32, 24, 16]
ZOOM = 4
BACKGROUNDS = [("dark", (0x20, 0x20, 0x20)), ("light", (0xF3, 0xF3, 0xF3))]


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


def preview(master: Path, out: Path) -> None:
    pad, gap = 24, 24
    label_h = 22
    font = ImageFont.load_default(size=13)
    icons = {s: render(master, s) for s in PREVIEW_SIZES}

    row_w = pad + sum(s + gap for s in PREVIEW_SIZES) + sum(s * ZOOM + gap for s in ENLARGED) + pad - gap
    row_h = pad + label_h + 256 + pad
    sheet = Image.new("RGB", (row_w, row_h * len(BACKGROUNDS)))
    draw = ImageDraw.Draw(sheet)

    for i, (name, bg) in enumerate(BACKGROUNDS):
        y0 = i * row_h
        draw.rectangle([0, y0, row_w, y0 + row_h], fill=bg)
        ink = (0xE6, 0xE7, 0xEA) if name == "dark" else (0x30, 0x30, 0x30)
        base = y0 + pad + label_h + 256  # icons sit on a shared baseline
        x = pad
        tiles = [(s, icons[s], f"{s}") for s in PREVIEW_SIZES]
        tiles += [
            (s * ZOOM, icons[s].resize((s * ZOOM, s * ZOOM), Image.NEAREST), f"{s} x{ZOOM}")
            for s in ENLARGED
        ]
        for w, img, label in tiles:
            draw.text((x, y0 + pad), label, fill=ink, font=font)
            sheet.paste(img, (x, base - w), img)
            x += w + gap
    out.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out)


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


def main() -> None:
    for svg in sorted(CANDIDATES.glob("?.svg")):
        preview(svg, svg.with_suffix(".png"))
        print("preview", svg.with_suffix(".png").relative_to(REPO))
    if MASTER.exists():
        preview(MASTER, ROOT / "preview.png")
        print("preview", (ROOT / "preview.png").relative_to(REPO))
        write_ico(MASTER, ICO)
        print("ico", ICO.relative_to(REPO))


if __name__ == "__main__":
    main()
