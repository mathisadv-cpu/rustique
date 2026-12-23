"""Dessine l'icône (une boussole) : python assets/icon.py"""
import math, struct, zlib, pathlib

def color(x, y):
    # Repère [-1, 1] ; renvoie RGBA.
    q = [max(abs(v) - .54, 0) for v in (x, y)]
    if math.hypot(*q) > .4: return (0, 0, 0, 0)
    r = math.hypot(x, y)
    if .62 < r < .74: return (245, 248, 247, 255)
    c = math.sqrt(.5)
    u, v = (x - y) * c, (x + y) * c          # axe de l'aiguille : vers le nord-est
    if abs(u) / .52 + abs(v) / .2 < 1:
        return (240, 122, 74, 255) if u > 0 else (245, 248, 247, 255)
    return (31, 95, 88, 255)

def render(n, s=5):
    out = bytearray()
    for j in range(n):
        for i in range(n):
            p = [color((i + (a + .5) / s) / n * 2 - 1, (j + (b + .5) / s) / n * 2 - 1) for a in range(s) for b in range(s)]
            al = sum(c[3] for c in p)
            out += bytes([sum(c[k] * c[3] for c in p) // al if al else 0 for k in range(3)] + [al // len(p)])
    return bytes(out)

def png(n, px):
    chunk = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d))
    raw = b''.join(b'\0' + px[y * n * 4:(y + 1) * n * 4] for y in range(n))
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', n, n, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(raw, 9)) + chunk(b'IEND', b'')

def bmp(n, px):
    rows = b''.join(bytes(b for x in range(n) for b in (lambda p: (p[2], p[1], p[0], p[3]))(px[(y * n + x) * 4:][:4])) for y in reversed(range(n)))
    return struct.pack('<IiiHHIIiiII', 40, n, n * 2, 1, 32, 0, 0, 0, 0, 0, 0) + rows + bytes((n + 31) // 32 * 4 * n)

here = pathlib.Path(__file__).parent
sizes = [16, 24, 32, 48, 256]
images = [(png if n == 256 else bmp)(n, render(n)) for n in sizes]
at, head = 6 + 16 * len(sizes), struct.pack('<HHH', 0, 1, len(sizes))
for n, data in zip(sizes, images):
    head += struct.pack('<BBBBHHII', n % 256, n % 256, 0, 0, 1, 32, len(data), at)
    at += len(data)
(here / 'rustique.ico').write_bytes(head + b''.join(images))
(here.parent / 'docs' / 'icon.png').write_bytes(images[-1])
