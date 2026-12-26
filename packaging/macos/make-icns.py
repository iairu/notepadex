#!/usr/bin/env python3
"""Writes a macOS .icns the way Apple's iconutil does, from PNG pictures.

    python3 -I packaging/macos/make-icns.py OUT.icns BIG.png [SIZE=FILE ...]

BIG.png (1024 x 1024 or larger) gives every size; SIZE=FILE gives one size
its own picture instead (sharper at small sizes), e.g. 16=icon-16.png.
A BIG.png of 512 leaves the 1024 one out: enough for a file's icon.

Every entry is 8-bit RGBA: Finder draws palette (indexed) or alpha-less PNG
entries as noise at the small sizes it uses in lists and the copy dialog,
while the Dock, which uses the big ones, looks right. The entries are the
ones iconutil writes for a full .iconset: a table of contents, ic04 and
ic05 (16 and 32 as ARGB, not PNG) and the PNG entries ic07 to ic14.
iconutil itself, on a Mac, is used by make-app.sh when it is there; this
script makes the committed fallback anywhere (needs Pillow).
"""
import io
import struct
import sys

from PIL import Image

# (type, pixels): the order iconutil writes them in.
ENTRIES = [
    (b'ic12', 64),    # 32 @2x
    (b'ic07', 128),   # 128
    (b'ic13', 256),   # 128 @2x
    (b'ic08', 256),   # 256
    (b'ic04', 16),    # 16, ARGB
    (b'ic14', 512),   # 256 @2x
    (b'ic09', 512),   # 512
    (b'ic10', 1024),  # 512 @2x
    (b'ic05', 32),    # 32, ARGB
    (b'ic11', 32),    # 16 @2x
]


def picture(sources, big, size):
    if size in sources:
        img = Image.open(sources[size]).convert('RGBA')
        if img.size != (size, size):
            img = img.resize((size, size), Image.LANCZOS)
        return img
    return big.resize((size, size), Image.LANCZOS)


def png(img):
    out = io.BytesIO()
    # Truecolour with alpha, never a palette.
    img.convert('RGBA').save(out, format='PNG', optimize=False)
    data = out.getvalue()
    assert data[25] == 6, 'PNG is not RGBA'
    return data


def packbits(channel):
    """Apple's icon run-length coding: a byte n < 0x80 starts n + 1 literal
    bytes, a byte n >= 0x80 repeats the next byte n - 125 times (3 to 130)."""
    out = bytearray()
    i, n = 0, len(channel)
    while i < n:
        run = 1
        while i + run < n and run < 130 and channel[i + run] == channel[i]:
            run += 1
        if run >= 3:
            out += bytes((run + 125, channel[i]))
            i += run
            continue
        start = i
        while i < n and i - start < 128:
            if i + 2 < n and channel[i] == channel[i + 1] == channel[i + 2]:
                break
            i += 1
        out.append(i - start - 1)
        out += channel[start:i]
    return bytes(out)


def argb(img):
    r, g, b, a = img.convert('RGBA').split()
    return b'ARGB' + b''.join(packbits(c.tobytes()) for c in (a, r, g, b))


def main(argv):
    if len(argv) < 2:
        sys.exit(__doc__)
    out, big_file, *rest = argv
    sources = {}
    for arg in rest:
        size, file = arg.split('=', 1)
        sources[int(size)] = file
    big = Image.open(big_file).convert('RGBA')
    if big.size[0] != big.size[1] or (big.size[0] < 1024 and big.size[0] != 512):
        sys.exit(f'{big_file}: need a square picture of 512 pixels, or 1024 or more')
    if big.size[0] > 1024:
        big = big.resize((1024, 1024), Image.LANCZOS)

    chunks = []
    for kind, size in ENTRIES:
        if size > big.size[0]:
            continue
        img = picture(sources, big, size)
        data = argb(img) if kind in (b'ic04', b'ic05') else png(img)
        chunks.append((kind, data))

    toc = b''.join(kind + struct.pack('>I', len(data) + 8) for kind, data in chunks)
    body = b'TOC ' + struct.pack('>I', len(toc) + 8) + toc
    body += b''.join(kind + struct.pack('>I', len(data) + 8) + data for kind, data in chunks)
    with open(out, 'wb') as f:
        f.write(b'icns' + struct.pack('>I', len(body) + 8) + body)


if __name__ == '__main__':
    main(sys.argv[1:])
