#!/usr/bin/env python3
"""Convert an `xwd -root` dump (24/32-bit TrueColor) to PNG with the
standard library only, for screenshots in CI containers.

    xwd_png.py screen.xwd screen.png
"""
import struct
import sys
import zlib


def convert(source: str, target: str) -> None:
    data = open(source, "rb").read()
    header = struct.unpack(">25I", data[:100])
    size, _, fmt, _, width, height, _, order, _, _, _, bpp, stride = header[:13]
    masks = header[14:17]
    colors = header[19]
    if fmt != 2 or bpp not in (24, 32):
        sys.exit(f"unsupported xwd: format {fmt}, {bpp} bits per pixel")
    pixels = data[size + colors * 12:]
    step = bpp // 8
    shifts = [(mask & -mask).bit_length() - 1 for mask in masks]
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        line = pixels[y * stride:(y + 1) * stride]
        for x in range(width):
            value = int.from_bytes(line[x * step:(x + 1) * step], "little" if order == 0 else "big")
            rows += bytes(((value & mask) >> shift) & 0xFF for mask, shift in zip(masks, shifts))

    def chunk(kind: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)

    with open(target, "wb") as out:
        out.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)) +
                  chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    convert(sys.argv[1], sys.argv[2])
