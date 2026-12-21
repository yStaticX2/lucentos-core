#!/usr/bin/env python3
"""PNG-Dateien in diesem Ordner verlustfrei verkleinern (die App schreibt sie unkomprimiert)."""
import pathlib, struct, zlib

for p in sorted(pathlib.Path(__file__).parent.rglob("*.png")):
    d, i, data, head = p.read_bytes(), 8, b"", b""
    while i < len(d):
        n, kind = struct.unpack(">I4s", d[i:i + 8])
        body = d[i + 8:i + 8 + n]
        head, data = (body, data) if kind == b"IHDR" else (head, data + body if kind == b"IDAT" else data)
        i += 12 + n
    chunk = lambda k, b: struct.pack(">I", len(b)) + k + b + struct.pack(">I", zlib.crc32(k + b))
    p.write_bytes(d[:8] + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(zlib.decompress(data), 9)) + chunk(b"IEND", b""))
    print(p.name, len(d), "->", p.stat().st_size)
