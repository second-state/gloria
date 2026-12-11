#!/usr/bin/env python3
"""Makes the WebP test files of this directory and the PNG file with the expected pixels of each.

The script draws each source picture itself. It needs the tools of libwebp (cwebp, dwebp, webpmux; version 1.6.0
made the committed files) and no Python package. Run it in this directory: `python3 make.py`.
`python3 make.py --large DIR` writes three pictures of 1024 by 1024 pixels into DIR for time measurements.

- `cwebp` encodes the pictures.
- `dwebp -nodither` (the reference decoder) writes the expected pixels. The test decodes the PNG file with the PNG
  decoder of the engine and compares each byte.
- The files `alpha-raw-*` and `alpha-coded-*` get their `ALPH` chunk from this script, because `cwebp` cannot
  select one filter. The script makes the filtered plane and wraps it.
- The files `synthetic-*` are VP8 frames from the small VP8 encoder of this script (`synthetic_frame`). They have
  the parts of the format that `cwebp` does not use: more than one token partition, the skip flag, segments with
  delta values, segments without a map, and filter levels that change with the kind of the macroblock. The modes
  and the coefficients are random, so the pictures have no meaning.
- `webpmux` makes the animations. The expected pixels of an animation are the pixels of its first frame
  (`*.frame.png`); the test puts them on a transparent canvas.
"""
import os, re, shutil, struct, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
TMP = tempfile.mkdtemp()


def run(*args):
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class Random:
    """A linear congruential generator, so that each run draws the same pictures."""

    def __init__(self, seed):
        self.state = seed

    def next(self, bound):
        self.state = (self.state * 6364136223846793005 + 1442695040888963407) & (2**64 - 1)
        return (self.state >> 33) % bound


def scene(width, height, alpha=False, seed=1):
    """Gradients, sharp edges, lines, and a region of noise. With `alpha`: a ramp, a hole, and a hard edge."""
    rnd = Random(seed)
    out = bytearray()
    for y in range(height):
        for x in range(width):
            r = x * 255 // max(width - 1, 1)
            g = y * 255 // max(height - 1, 1)
            b = (x + y) * 255 // max(width + height - 2, 1)
            if width // 8 <= x < width // 3 and height // 6 <= y < height // 2:
                r, g, b = 250, 20, 30
            if (x * 2 + y) % 23 == 0:
                r, g, b = 255, 255, 255
            if x > width * 2 // 3 and y > height // 2:
                r, g, b = rnd.next(256), rnd.next(256), rnd.next(256)
            if (x - width // 2) ** 2 + (y - height * 3 // 4) ** 2 < (min(width, height) // 5) ** 2:
                r, g, b = 10, 40, 220
            a = 255
            if alpha:
                a = x * 255 // max(width - 1, 1)
                if y < height // 4:
                    a = 255
                if width // 2 <= x < width * 3 // 4 and height // 3 <= y < height * 2 // 3:
                    a = 0
            out += bytes((r, g, b, a))
    return bytes(out)


def blocks(width, height, colors, seed=7):
    """Blocks and stripes with a small number of colors."""
    rnd = Random(seed)
    table = [(rnd.next(256), rnd.next(256), rnd.next(256), 255) for _ in range(colors)]
    out = bytearray()
    for y in range(height):
        for x in range(width):
            index = ((x // 5) * 3 + (y // 3) * 7 + (x * y) // 11) % colors
            out += bytes(table[index])
    return bytes(out)


def gray(width, height):
    out = bytearray()
    for y in range(height):
        for x in range(width):
            v = (x * 7 + y * 13 + (x * y) % 17) % 256
            out += bytes((v, v, v, 255))
    return bytes(out)


def flat(width, height, color):
    return bytes(color) * (width * height)


def write_pam(path, width, height, rgba):
    with open(path, 'wb') as f:
        f.write(b'P7\nWIDTH %d\nHEIGHT %d\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n' % (width, height))
        f.write(rgba)


def encode(name, width, height, rgba, *options):
    source = os.path.join(TMP, name + '.pam')
    write_pam(source, width, height, rgba)
    run('cwebp', '-quiet', *options, source, '-o', os.path.join(HERE, name + '.webp'))


def chunks(data):
    """The chunks of a WebP file."""
    at, out = 12, []
    while at + 8 <= len(data):
        size = struct.unpack('<I', data[at + 4:at + 8])[0]
        out.append((data[at:at + 4], data[at + 8:at + 8 + size]))
        at += 8 + size + (size & 1)
    return out


def riff(parts):
    body = b'WEBP'
    for name, payload in parts:
        body += name + struct.pack('<I', len(payload)) + payload + (b'\0' if len(payload) & 1 else b'')
    return b'RIFF' + struct.pack('<I', len(body)) + body


def vp8x(width, height, flags):
    w, h = width - 1, height - 1
    return (b'VP8X', bytes((flags, 0, 0, 0, w & 255, w >> 8 & 255, w >> 16, h & 255, h >> 8 & 255, h >> 16)))


def filtered(plane, width, height, method):
    """The alpha plane after the filter `method` (1: horizontal, 2: vertical, 3: gradient)."""
    out = bytearray(plane)
    for y in range(height):
        for x in range(width):
            i = y * width + x
            if y == 0:
                prediction = plane[i - 1] if x > 0 else 0
            elif x == 0:
                prediction = plane[i - width]
            elif method == 1:
                prediction = plane[i - 1]
            elif method == 2:
                prediction = plane[i - width]
            else:
                prediction = max(0, min(255, plane[i - 1] + plane[i - width] - plane[i - width - 1]))
            out[i] = (plane[i] - prediction) & 255
    return bytes(out)


def with_alpha_chunk(name, width, height, rgba, method, coded):
    """A lossy file whose `ALPH` chunk has the filter `method`. `coded`: the plane has lossless compression."""
    encode('tmp', width, height, rgba, '-q', '60', '-noalpha')
    with open(os.path.join(HERE, 'tmp.webp'), 'rb') as f:
        frame = [c for c in chunks(f.read()) if c[0] == b'VP8 '][0]
    os.remove(os.path.join(HERE, 'tmp.webp'))
    plane = filtered(rgba[3::4], width, height, method) if method else rgba[3::4]
    if coded:
        # A lossless image whose green component is the plane. The chunk has the stream without its 5-byte header.
        image = b''.join(bytes((0, v, 0, 255)) for v in plane)
        encode('tmp', width, height, image, '-lossless', '-z', '6')
        with open(os.path.join(HERE, 'tmp.webp'), 'rb') as f:
            stream = [c for c in chunks(f.read()) if c[0] == b'VP8L'][0][1]
        os.remove(os.path.join(HERE, 'tmp.webp'))
        payload = bytes((method << 2 | 1,)) + stream[5:]
    else:
        payload = bytes((method << 2,)) + plane
    with open(os.path.join(HERE, name + '.webp'), 'wb') as f:
        f.write(riff([vp8x(width, height, 0x10), (b'ALPH', payload), frame]))


class BoolEncoder:
    """The boolean encoder of RFC 6386, section 7.3."""

    def __init__(self):
        self.out = bytearray()
        self.range = 255
        self.bottom = 0
        self.bit_count = 24

    def bit(self, probability, value):
        split = 1 + (((self.range - 1) * probability) >> 8)
        if value:
            self.bottom += split
            self.range -= split
        else:
            self.range = split
        while self.range < 128:
            self.range <<= 1
            if self.bottom & (1 << 31):
                i = len(self.out) - 1
                while i >= 0 and self.out[i] == 255:
                    self.out[i] = 0
                    i -= 1
                self.out[i] += 1
            self.bottom = (self.bottom << 1) & 0xFFFFFFFF
            self.bit_count -= 1
            if self.bit_count == 0:
                self.out.append(self.bottom >> 24)
                self.bottom &= 0xFFFFFF
                self.bit_count = 8

    def literal(self, count, value):
        for i in reversed(range(count)):
            self.bit(128, value >> i & 1)

    def finish(self):
        for _ in range(32):
            self.bit(128, 0)
        return bytes(self.out)


def tables():
    with open(os.path.join(HERE, '..', '..', 'src', 'webp', 'tables.rs')) as f:
        text = f.read()
    def table(name):
        body = text.split('const %s:' % name)[1].split('= [')[1].split('];')[0]
        return [int(v) for v in re.findall(r'\d+', body)]
    return table('COEFF_UPDATE_PROBS'), table('COEFF_PROBS'), table('BMODE_PROBS')


BANDS = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0]
CATEGORIES = [[173, 148, 140], [176, 155, 140, 135], [180, 157, 141, 134, 130], [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]]
# The tree of the mode of a subblock (RFC 6386, section 11.2), and the bits that give each mode.
MODE_TREE = [0, 2, -1, 4, -2, 6, 8, 12, -3, 10, -5, -6, -4, 14, -7, 16, -8, -9]
MODE_BITS = {}
for mode in range(10):
    todo = [(0, [])]
    while todo:
        node, bits = todo.pop()
        for bit in (0, 1):
            target = MODE_TREE[node + bit]
            if target > 0:
                todo.append((target, bits + [(node >> 1, bit)]))
            elif -target == mode:
                MODE_BITS[mode] = bits + [(node >> 1, bit)]


def write_block(enc, probs, kind, context, first, values):
    """Writes the coefficients of one block from the position `first`. The last value is not zero.
    Returns the position after the last value."""
    def at(position, context):
        return ((kind * 8 + BANDS[position]) * 3 + context) * 11
    n = first
    p = at(n, context)
    for i, value in enumerate(values):
        if i == 0 or values[i - 1] != 0:
            enc.bit(probs[p], 1)            # not the end of the block
        if value == 0:
            enc.bit(probs[p + 1], 0)
            n += 1
            p = at(n, 0)
            continue
        enc.bit(probs[p + 1], 1)
        size = abs(value)
        if size == 1:
            enc.bit(probs[p + 2], 0)
        else:
            enc.bit(probs[p + 2], 1)
            if size <= 4:
                enc.bit(probs[p + 3], 0)
                enc.bit(probs[p + 4], size > 2)
                if size > 2:
                    enc.bit(probs[p + 5], size - 3)
            else:
                enc.bit(probs[p + 3], 1)
                if size <= 10:
                    enc.bit(probs[p + 6], 0)
                    enc.bit(probs[p + 7], size > 6)
                    if size <= 6:
                        enc.bit(159, size - 5)
                    else:
                        enc.bit(165, (size - 7) >> 1)
                        enc.bit(145, (size - 7) & 1)
                else:
                    enc.bit(probs[p + 6], 1)
                    category = 0 if size < 19 else 1 if size < 35 else 2 if size < 67 else 3
                    enc.bit(probs[p + 8], category >> 1)
                    enc.bit(probs[p + 9 + (category >> 1)], category & 1)
                    extra = size - 3 - (8 << category)
                    table = CATEGORIES[category]
                    for j, probability in enumerate(table):
                        enc.bit(probability, extra >> (len(table) - 1 - j) & 1)
        enc.bit(128, value < 0)
        n += 1
        p = at(n, 1 if size == 1 else 2)
    if n < 16:
        enc.bit(probs[p], 0)                # the end of the block
    return n


def signed(enc, count, value):
    enc.bit(128, 1)
    enc.literal(count, abs(value))
    enc.bit(128, value < 0)


def synthetic_frame(name, mb_width, mb_height, seed, log2_partitions=0, simple_filter=0, segments=None, skip=False,
                    deltas=False, sharpness=0):
    """A VP8 key frame with random modes and random coefficients, for the parts of the format that `cwebp` does
    not use. `segments`: 'delta', 'absolute', or 'no-map' (the header has the values, and no macroblock has a
    number). `skip`: macroblocks without coefficients have the skip flag. `deltas`: the filter level changes with
    the kind of the macroblock."""
    update, probs, mode_probs = tables()
    probs = list(probs)
    rnd = Random(seed)
    first = BoolEncoder()
    first.literal(2, 0)                 # the color space and the clamping type
    segment_probs = [120, 200, 80]
    first.bit(128, segments is not None)
    if segments:
        first.bit(128, segments != 'no-map')
        first.bit(128, 1)               # the values of the segments follow
        first.bit(128, segments == 'absolute')
        for value in ([12, 30, 5, 20] if segments == 'absolute' else [-6, 9, 0, 14]):
            signed(first, 7, value)
        for value in ([10, 45, 0, 63] if segments == 'absolute' else [-20, 25, 3, -3]):
            signed(first, 6, value)
        if segments != 'no-map':
            for probability in segment_probs:
                first.bit(128, 1)
                first.literal(8, probability)
    first.bit(128, simple_filter)
    first.literal(6, 20)                # the level of the loop filter
    first.literal(3, sharpness)
    first.bit(128, deltas)
    if deltas:
        first.bit(128, 1)
        for value in (8, 0, 0, 0, -15, 0, 0, 0):
            if value:
                signed(first, 6, value)
            else:
                first.bit(128, 0)
    first.literal(2, log2_partitions)
    first.literal(7, 12)                # the quantizer index
    for value in (0, 3, -4, -2, 5):
        if value:
            signed(first, 4, value)
        else:
            first.bit(128, 0)
    first.bit(128, 0)                   # the probabilities are not kept
    for i, probability in enumerate(update):
        change = rnd.next(40) == 0
        first.bit(probability, change)
        if change:
            probs[i] = 1 + rnd.next(255)
            first.literal(8, probs[i])
    first.bit(128, skip)
    if skip:
        first.literal(8, 150)
    count = 1 << log2_partitions
    partitions = [BoolEncoder() for _ in range(count)]

    def block_values(start, limit):
        """Random coefficients for the positions from `start`. Most blocks are empty or short."""
        length = (0, 0, 0, 1, 1, 2, 3, 16 - start)[rnd.next(8)]
        values = []
        for _ in range(length):
            kind = rnd.next(10)
            size = 0 if kind < 3 else 1 + rnd.next(4) if kind < 8 else 1 + rnd.next(limit)
            values.append(-size if rnd.next(2) else size)
        while values and values[-1] == 0:
            values.pop()
        return values

    # The same state as the decoder has: the modes and the "has a coefficient" flags above and at the left.
    top_modes = [0] * (mb_width * 4)
    top_nonzero = [[0] * 9 for _ in range(mb_width)]
    for y in range(mb_height):
        tokens = partitions[y & (count - 1)]
        left_modes = [0] * 4
        left = [0] * 9
        for x in range(mb_width):
            top = top_nonzero[x]
            if segments and segments != 'no-map':
                segment = rnd.next(4)
                first.bit(segment_probs[0], segment >> 1)
                first.bit(segment_probs[1 + (segment >> 1)], segment & 1)
            skipped = skip and rnd.next(3) == 0
            if skip:
                first.bit(150, skipped)
            sub_modes = rnd.next(3) == 0
            first.bit(145, not sub_modes)
            if sub_modes:
                for row in range(4):
                    for column in range(4):
                        mode = rnd.next(10)
                        for node, bit in MODE_BITS[mode]:
                            first.bit(mode_probs[(top_modes[x * 4 + column] * 10 + left_modes[row]) * 9 + node], bit)
                        top_modes[x * 4 + column] = left_modes[row] = mode
            else:
                # The numbers of the modes: 0 DC, 1 "true motion", 2 vertical, 3 horizontal.
                luma = rnd.next(4)
                first.bit(156, luma in (1, 3))
                if luma in (1, 3):
                    first.bit(128, luma == 1)
                else:
                    first.bit(163, luma == 2)
                for i in range(4):
                    top_modes[x * 4 + i] = left_modes[i] = luma
            chroma = rnd.next(4)
            first.bit(142, chroma > 0)
            if chroma > 0:
                first.bit(114, chroma > 1)
                if chroma > 1:
                    first.bit(183, chroma - 2)
            if skipped:
                kept = (top[8], left[8])
                top[:] = [0] * 9
                left[:] = [0] * 9
                if sub_modes:
                    top[8], left[8] = kept
                continue
            start, kind = 0, 3
            if not sub_modes:
                end = write_block(tokens, probs, 1, top[8] + left[8], 0, block_values(0, 60))
                top[8] = left[8] = int(end > 0)
                start, kind = 1, 0
            for row in range(4):
                for column in range(4):
                    end = write_block(tokens, probs, kind, top[column] + left[row], start, block_values(start, 200))
                    top[column] = left[row] = int(end > start)
            for plane in (4, 6):
                for row in range(2):
                    for column in range(2):
                        end = write_block(tokens, probs, 2, top[plane + column] + left[plane + row], 0, block_values(0, 200))
                        top[plane + column] = left[plane + row] = int(end > 0)
    first = first.finish()
    partitions = [p.finish() for p in partitions]
    width, height = mb_width * 16 - 5, mb_height * 16 - 3
    tag = len(first) << 5 | 1 << 4
    frame = bytes((tag & 255, tag >> 8 & 255, tag >> 16)) + b'\x9d\x01\x2a' + struct.pack('<HH', width, height) + first
    for p in partitions[:-1]:
        frame += bytes((len(p) & 255, len(p) >> 8 & 255, len(p) >> 16))
    frame += b''.join(partitions)
    with open(os.path.join(HERE, name + '.webp'), 'wb') as f:
        f.write(riff([(b'VP8 ', frame)]))


def main():
    for name in os.listdir(HERE):
        if name.endswith('.webp') or name.endswith('.png'):
            os.remove(os.path.join(HERE, name))
    w, h = 97, 61
    picture, clear = scene(w, h), scene(w, h, alpha=True)
    # Lossy pictures.
    encode('lossy-q10', w, h, picture, '-q', '10')
    encode('lossy-q50', w, h, picture, '-q', '50', '-m', '6')
    encode('lossy-q90', w, h, picture, '-q', '90', '-sharp_yuv')
    encode('lossy-q100', w, h, picture, '-q', '100')
    encode('lossy-simple-filter', w, h, picture, '-q', '40', '-nostrong', '-f', '80')
    encode('lossy-no-filter', w, h, picture, '-q', '40', '-f', '0')
    encode('lossy-sharpness', w, h, picture, '-q', '30', '-f', '100', '-sharpness', '6')
    encode('lossy-one-segment', w, h, picture, '-q', '50', '-segments', '1', '-sns', '0')
    encode('lossy-fast', w, h, picture, '-q', '60', '-m', '0')
    encode('lossy-segments', 200, 150, scene(200, 150, seed=3), '-q', '30', '-segments', '4', '-sns', '100', '-pass', '4')
    encode('lossy-large', 240, 176, scene(240, 176, seed=5), '-q', '35')
    encode('lossy-1x1', 1, 1, flat(1, 1, (200, 100, 50, 255)), '-q', '80')
    encode('lossy-16x16', 16, 16, scene(16, 16), '-q', '80')
    encode('lossy-17x33', 17, 33, scene(17, 33), '-q', '70')
    encode('lossy-203x5', 203, 5, scene(203, 5), '-q', '70')
    encode('lossy-3x100', 3, 100, scene(3, 100), '-q', '70')
    encode('lossy-flat', 64, 48, flat(64, 48, (30, 160, 90, 255)), '-q', '50')
    encode('lossy-gray', 50, 40, gray(50, 40), '-q', '20', '-f', '100', '-strong')
    # Lossy pictures with an alpha plane.
    encode('alpha-coded', w, h, clear, '-q', '60', '-alpha_method', '1', '-alpha_filter', 'best')
    encode('alpha-coded-fast', w, h, clear, '-q', '60', '-alpha_filter', 'fast')
    encode('alpha-coded-plain', w, h, clear, '-q', '60', '-alpha_filter', 'none')
    encode('alpha-raw', w, h, clear, '-q', '60', '-alpha_method', '0', '-alpha_filter', 'none')
    encode('alpha-levels', w, h, clear, '-q', '60', '-alpha_q', '40')
    encode('alpha-1x1', 1, 1, flat(1, 1, (200, 100, 50, 90)), '-q', '80')
    for method in (1, 2, 3):
        with_alpha_chunk('alpha-raw-filter%d' % method, w, h, clear, method, False)
        with_alpha_chunk('alpha-coded-filter%d' % method, w, h, clear, method, True)
    # Lossless pictures.
    encode('lossless-z0', w, h, picture, '-z', '0')
    encode('lossless-z3', w, h, picture, '-z', '3')
    encode('lossless-z6', w, h, picture, '-z', '6')
    encode('lossless-z9', w, h, picture, '-z', '9')
    encode('lossless-alpha', w, h, clear, '-lossless', '-exact')
    encode('lossless-alpha-clean', w, h, clear, '-lossless')
    encode('lossless-near', w, h, picture, '-near_lossless', '40')
    encode('lossless-colors2', 61, 37, blocks(61, 37, 2), '-lossless')
    encode('lossless-colors4', 61, 37, blocks(61, 37, 4), '-lossless')
    encode('lossless-colors16', 61, 37, blocks(61, 37, 16), '-lossless')
    encode('lossless-colors200', 61, 37, blocks(61, 37, 200), '-lossless')
    encode('lossless-colors200-z9', 61, 37, blocks(61, 37, 200), '-z', '9')
    encode('lossless-gray', 50, 40, gray(50, 40), '-lossless')
    encode('lossless-large', 240, 176, scene(240, 176, seed=5), '-z', '9')
    encode('lossless-large-fast', 240, 176, scene(240, 176, seed=5), '-z', '1')
    encode('lossless-1x1', 1, 1, flat(1, 1, (200, 100, 50, 255)), '-lossless')
    encode('lossless-1x64', 1, 64, scene(1, 64), '-lossless')
    encode('lossless-300x1', 300, 1, scene(300, 1), '-lossless')
    encode('lossless-flat', 64, 48, flat(64, 48, (30, 160, 90, 255)), '-lossless')
    # VP8 frames from the encoder of this script.
    synthetic_frame('synthetic-parts2', 5, 5, 11, log2_partitions=1)
    synthetic_frame('synthetic-parts4', 4, 7, 12, log2_partitions=2, simple_filter=1, segments='delta', skip=True)
    synthetic_frame('synthetic-parts8', 3, 11, 13, log2_partitions=3, segments='absolute', skip=True, deltas=True, sharpness=3)
    synthetic_frame('synthetic-no-map', 6, 4, 14, segments='no-map', deltas=True, sharpness=7)
    synthetic_frame('synthetic-skip', 6, 4, 15, skip=True, simple_filter=1, deltas=True)
    # The expected pixels.
    for name in sorted(os.listdir(HERE)):
        if name.endswith('.webp'):
            path = os.path.join(HERE, name)
            run('dwebp', '-quiet', '-nodither', path, '-o', path[:-5] + '.png')
    # Animations. The first frame gives the pixels; the test knows its offset.
    encode('frame-small', 33, 21, scene(33, 21, alpha=True, seed=9), '-lossless', '-exact')
    encode('frame-small-lossy', 33, 21, scene(33, 21, alpha=True, seed=9), '-q', '50')
    def path(name):
        return os.path.join(HERE, name)
    run('webpmux', '-frame', path('lossy-q50.webp'), '+100+0+0', '-frame', path('lossless-z3.webp'), '+100+0+0', '-o', path('animation-full.webp'))
    run('webpmux', '-frame', path('frame-small.webp'), '+100+20+10', '-frame', path('lossless-z3.webp'), '+100+0+0', '-o', path('animation-offset.webp'))
    run('webpmux', '-frame', path('frame-small-lossy.webp'), '+100+64+40', '-frame', path('lossy-q50.webp'), '+100+0+0+1-b', '-o', path('animation-offset-alpha.webp'))
    for name in ('frame-small', 'frame-small-lossy'):
        run('dwebp', '-quiet', '-nodither', path(name + '.webp'), '-o', path(name + '.png'))
    # The WebP files of the page `crates/gloria-ref/pages/images.html`, from the pictures of that directory.
    pages = os.path.join(HERE, '..', '..', '..', 'gloria-ref', 'pages')
    run('cwebp', '-quiet', '-q', '80', os.path.join(pages, 'scene.png'), '-o', os.path.join(pages, 'scene.webp'))
    run('cwebp', '-quiet', '-lossless', os.path.join(pages, 'tiny.png'), '-o', os.path.join(pages, 'tiny.webp'))
    shutil.copyfile(path('alpha-coded.webp'), os.path.join(pages, 'alpha.webp'))
    shutil.copyfile(path('animation-offset.webp'), os.path.join(pages, 'animation.webp'))


def large(directory):
    """Three pictures of 1024 by 1024 pixels for the measurements of `docs/performance.md`. They are not committed."""
    global HERE
    HERE = directory
    side = 1024
    encode('large-lossy', side, side, scene(side, side, seed=21), '-q', '75')
    encode('large-lossy-alpha', side, side, scene(side, side, alpha=True, seed=21), '-q', '75')
    encode('large-lossless', side, side, scene(side, side, alpha=True, seed=21), '-lossless', '-exact')


if __name__ == '__main__':
    if len(sys.argv) == 3 and sys.argv[1] == '--large':
        large(os.path.abspath(sys.argv[2]))
    else:
        main()
