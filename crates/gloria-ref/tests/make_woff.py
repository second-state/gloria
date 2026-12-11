#!/usr/bin/env python3
"""Makes pages/blocks.woff from pages/blocks.ttf: the same tables with the compression of zlib (WOFF 1)."""
import os
import struct
import zlib

pages = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "pages")
with open(os.path.join(pages, "blocks.ttf"), "rb") as f:
    ttf = f.read()

flavor, count = struct.unpack(">IH", ttf[:6])
tables = []
for i in range(count):
    tag, checksum, offset, length = struct.unpack(">4sIII", ttf[12 + 16 * i : 28 + 16 * i])
    data = ttf[offset : offset + length]
    packed = zlib.compress(data, 9)
    # A table that does not become smaller is stored as it is.
    tables.append((tag, checksum, data, packed if len(packed) < len(data) else data))

directory = b""
body = b""
offset = 44 + 20 * count
for tag, checksum, data, stored in tables:
    directory += struct.pack(">4sIIII", tag, offset, len(stored), len(data), checksum)
    padded = stored + b"\0" * (-len(stored) % 4)
    body += padded
    offset += len(padded)

header = struct.pack(">4sIIHHIHHIIIII", b"wOFF", flavor, offset, count, 0, len(ttf), 1, 0, 0, 0, 0, 0, 0)
with open(os.path.join(pages, "blocks.woff"), "wb") as f:
    f.write(header + directory + body)
