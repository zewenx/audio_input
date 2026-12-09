#!/usr/bin/env python3
"""Regenerate every derived icon from the SVG masters in ``assets/``.

Requires ``rsvg-convert`` (librsvg) and, for the ``.icns``, macOS ``iconutil``:

    python3 scripts/build-icons.py

Outputs
    Sources/AudioInput/Resources/AppIcon.icns     macOS app icon, all sizes
    Sources/AudioInput/Resources/MenuBarIcon.png   macOS menu bar template (22 pt @2x)
    assets/icon-512.png                           README / docs logo
    windows-app/resources/icon.ico                Windows .exe icon
    windows-app/resources/icon-64.rgba            raw RGBA pixels for the egui window icon

``assets/icon.svg`` is full-bleed. The macOS app icon gets the platform's ~10 %
transparent margin around the tile by widening the viewBox.
"""

from __future__ import annotations

import shutil
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MASTER = ROOT / "assets" / "icon.svg"
MENUBAR = ROOT / "assets" / "menubar-icon.svg"

MACOS_RESOURCES = ROOT / "Sources" / "AudioInput" / "Resources"
WINDOWS_RESOURCES = ROOT / "windows-app" / "resources"

# macOS iconset: file name -> pixel size
ICONSET = {
    "icon_16x16.png": 16,
    "icon_16x16@2x.png": 32,
    "icon_32x32.png": 32,
    "icon_32x32@2x.png": 64,
    "icon_128x128.png": 128,
    "icon_128x128@2x.png": 256,
    "icon_256x256.png": 256,
    "icon_256x256@2x.png": 512,
    "icon_512x512.png": 512,
    "icon_512x512@2x.png": 1024,
}
ICO_SIZES = (16, 24, 32, 48, 64, 256)
WINDOW_ICON_SIZE = 64  # 64 x 64 x 4 bytes = 16 KB embedded in the Windows exe
MENUBAR_PIXELS = 44  # 22 pt @2x


def render(svg: bytes, size: int) -> bytes:
    """Rasterise an SVG to an RGBA PNG of ``size`` x ``size`` pixels."""
    return subprocess.run(
        ["rsvg-convert", "--format=png", "--width", str(size), "--height", str(size)],
        input=svg,
        check=True,
        capture_output=True,
    ).stdout


def macos_master() -> bytes:
    """The master with a transparent margin, per the macOS app icon grid."""
    svg = MASTER.read_bytes()
    marker = b'viewBox="0 0 1024 1024"'
    if marker not in svg:
        sys.exit(f"{MASTER}: expected {marker!r} not found")
    return svg.replace(marker, b'viewBox="-100 -100 1224 1224"', 1)


def decode_png(png: bytes) -> tuple[int, int, bytes]:
    """Decode a non-interlaced 8-bit RGB/RGBA PNG to raw RGBA pixels."""
    if png[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos, idat, header = 8, bytearray(), None
    while pos < len(png):
        (length,), kind = struct.unpack(">I", png[pos : pos + 4]), png[pos + 4 : pos + 8]
        body = png[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
        pos += 12 + length
    width, height, depth, color, _, _, interlace = header
    if depth != 8 or color not in (2, 6) or interlace != 0:
        raise ValueError(f"unsupported PNG format: depth={depth} color={color} interlace={interlace}")

    bpp = 4 if color == 6 else 3
    stride = width * bpp
    raw = zlib.decompress(idat)
    out, prev = bytearray(), bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        filter_type, row = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for x in range(stride):
            left = row[x - bpp] if x >= bpp else 0
            up = prev[x]
            corner = prev[x - bpp] if x >= bpp else 0
            if filter_type == 1:
                row[x] = (row[x] + left) & 0xFF
            elif filter_type == 2:
                row[x] = (row[x] + up) & 0xFF
            elif filter_type == 3:
                row[x] = (row[x] + (left + up) // 2) & 0xFF
            elif filter_type == 4:
                p = left + up - corner
                pa, pb, pc = abs(p - left), abs(p - up), abs(p - corner)
                pred = left if (pa <= pb and pa <= pc) else (up if pb <= pc else corner)
                row[x] = (row[x] + pred) & 0xFF
        out += row
        prev = row

    if bpp == 3:  # RGB -> RGBA
        rgba = bytearray(width * height * 4)
        rgba[0::4], rgba[1::4], rgba[2::4], rgba[3::4] = out[0::3], out[1::3], out[2::3], b"\xff" * (width * height)
        out = rgba
    return width, height, bytes(out)


def dib(size: int, rgba: bytes) -> bytes:
    """An uncompressed 32-bit BGRA DIB (BITMAPINFOHEADER, rows bottom-up, AND mask)."""
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, size * size * 4, 0, 0, 0, 0)
    rows = b"".join(rgba[y * size * 4 : (y + 1) * size * 4] for y in reversed(range(size)))
    bgra = bytearray(len(rows))
    bgra[0::4], bgra[1::4], bgra[2::4], bgra[3::4] = rows[2::4], rows[1::4], rows[0::4], rows[3::4]
    mask_row = ((size + 31) // 32) * 4
    return header + bytes(bgra) + b"\x00" * (mask_row * size)


def build_ico(rendered: dict[int, bytes]) -> bytes:
    """Small sizes as DIBs and 256 as PNG — the layout Windows icon tools emit."""
    images = []
    for size in ICO_SIZES:
        if size == 256:
            images.append((size, rendered[size]))
        else:
            width, height, rgba = decode_png(rendered[size])
            assert (width, height) == (size, size)
            images.append((size, dib(size, rgba)))
    offset = 6 + 16 * len(images)
    directory, blobs = b"", bytearray()
    for size, data in images:
        directory += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset + len(blobs))
        blobs += data
    return struct.pack("<HHH", 0, 1, len(images)) + directory + bytes(blobs)


def main() -> None:
    if not shutil.which("rsvg-convert"):
        sys.exit("rsvg-convert not found — brew install librsvg")

    full_bleed = MASTER.read_bytes()
    macos = macos_master()
    MACOS_RESOURCES.mkdir(parents=True, exist_ok=True)
    WINDOWS_RESOURCES.mkdir(parents=True, exist_ok=True)

    # macOS app icon
    with tempfile.TemporaryDirectory() as tmp:
        iconset = Path(tmp) / "AppIcon.iconset"
        iconset.mkdir()
        for name, size in ICONSET.items():
            (iconset / name).write_bytes(render(macos, size))
        icns = MACOS_RESOURCES / "AppIcon.icns"
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(icns)], check=True)
    print(f"wrote {icns.relative_to(ROOT)}")

    # macOS menu bar template
    menubar = MACOS_RESOURCES / "MenuBarIcon.png"
    menubar.write_bytes(render(MENUBAR.read_bytes(), MENUBAR_PIXELS))
    print(f"wrote {menubar.relative_to(ROOT)}")

    # Docs logo
    (ROOT / "assets" / "icon-512.png").write_bytes(render(full_bleed, 512))
    print("wrote assets/icon-512.png")

    # Windows: .exe icon + raw pixels for the window icon
    rendered = {size: render(full_bleed, size) for size in ICO_SIZES}
    ico = WINDOWS_RESOURCES / "icon.ico"
    ico.write_bytes(build_ico(rendered))
    print(f"wrote {ico.relative_to(ROOT)}")

    width, height, rgba = decode_png(render(full_bleed, WINDOW_ICON_SIZE))
    assert (width, height) == (WINDOW_ICON_SIZE, WINDOW_ICON_SIZE)
    raw = WINDOWS_RESOURCES / "icon-64.rgba"
    raw.write_bytes(rgba)
    print(f"wrote {raw.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
