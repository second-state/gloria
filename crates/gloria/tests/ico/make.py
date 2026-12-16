#!/usr/bin/env python3
"""Writes the ICO files of this directory. Run it in this directory: `python3 make.py`."""
import struct, zlib

RED, GREEN, BLUE, CLEAR = (255, 0, 0, 255), (0, 128, 0, 255), (0, 0, 255, 255), (0, 0, 0, 0)


def png(w, h, color):
    rows = b''.join(b'\0' + bytes(color) * w for _ in range(h))
    chunk = lambda name, data: struct.pack('>I', len(data)) + name + data + struct.pack('>I', zlib.crc32(name + data))
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b'')


def dib(w, h, bits, at, alpha=True):
    """`at(x, y)` gives the RGBA color. A color without alpha is in the mask."""
    palette = [RED, GREEN, BLUE, (255, 255, 255, 255)][:1 << bits] if bits <= 8 else []
    out = struct.pack('<IiiHHIIiiII', 40, w, h * 2, 1, bits, 0, 0, 0, 0, len(palette), 0)
    out += b''.join(bytes((c[2], c[1], c[0], 0)) for c in palette)
    mask = b''
    for y in reversed(range(h)):
        row, bitsum, m = b'', 0, 0
        for x in range(w):
            c = at(x, y)
            m = m << 1 | (c[3] == 0)
            if bits == 32:
                row += bytes((c[2], c[1], c[0], c[3] if alpha else 0))
            elif bits == 24:
                row += bytes((c[2], c[1], c[0]))
            elif bits == 16:
                row += struct.pack('<H', (c[0] >> 3) << 10 | (c[1] >> 3) << 5 | c[2] >> 3)
            else:
                bitsum = bitsum << bits | (palette.index(c) if c in palette else 0)
        if bits <= 8:
            size = (w * bits + 7) // 8
            row = (bitsum << (size * 8 - w * bits)).to_bytes(size, 'big')
        out += row + b'\0' * (-len(row) % 4)
        size = (w + 31) // 32 * 4
        mask += (m << (size * 8 - w)).to_bytes(size, 'big')
    return out + mask


def ico(images, kind=1):
    out, at, data = struct.pack('<HHH', 0, kind, len(images)), 6 + 16 * len(images), b''
    for w, h, bits, d in images:
        out += struct.pack('<BBBBHHII', w % 256, h % 256, 0, 0, 1, bits, len(d), at + len(data))
        data += d
    return out + data


def pattern(x, y):
    return RED if y < 2 else GREEN if x < 3 else CLEAR if x == 4 else BLUE


if __name__ == '__main__':
    for bits in (4, 8, 16, 24, 32):
        open(f'b{bits}.ico', 'wb').write(ico([(9, 5, bits, dib(9, 5, bits, pattern))]))
    open('b1.ico', 'wb').write(ico([(9, 5, 1, dib(9, 5, 1, lambda x, y: CLEAR if x == 8 else GREEN if x % 2 else RED))]))
    open('mask32.ico', 'wb').write(ico([(9, 5, 32, dib(9, 5, 32, pattern, False))]))
    open('cursor.cur', 'wb').write(ico([(9, 5, 24, dib(9, 5, 24, pattern))], 2))
    solid = lambda n, c: (n, n, 32, png(n, n, c) if n == 48 else dib(n, n, 32, lambda x, y: c))
    open('sizes.ico', 'wb').write(ico([solid(16, RED), solid(48, BLUE), solid(32, GREEN)]))
