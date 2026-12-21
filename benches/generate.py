"""Rebuild byte-exact stress files and the PNG/JPEG probes."""
from pathlib import Path
import hashlib, struct, subprocess, zlib

root = Path(__file__).resolve().parents[1] / "fixtures"
seed = 20261212
for name, data in {
    "lf.md": b"one\ntwo\n", "crlf.txt": b"a\r\nb\r\n",
    "bom.markdown": b"\xef\xbb\xbfhi\r\n",
    "no-final.md": b"one\ntwo", "mixed.md": b"a\r\nb\nc\r",
    "invalid.md": b"hello\x80\xff", "Пример 1.md": "Привет\n".encode(),
}.items():
    (root / "formats" / name).write_bytes(data)

for count in (10000, 100000):
    state = seed
    with (root / f"large-{count//1000}k.md").open("wb") as file:
        for i in range(count):
            state = (state * 1664525 + 1013904223) % 2**32
            template = ("## Section", "", "Visit **Братислава**", "and the river 🌍",
                        "", "- [x] Done", "- [ ] Review", "", "> Notes", "")[i%10]
            file.write(((f"{template} {state:08x}" if template else "")+"\n").encode())
(root / "long-line.md").write_bytes(("Aя🌍中"*25000).encode())

def chunk(name, data):
    return struct.pack(">I",len(data))+name+data+struct.pack(">I",zlib.crc32(name+data))

def png(w, h, raw):
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR",struct.pack(">IIBBBBB",w,h,8,2,0,0,0))
            + chunk(b"IDAT",zlib.compress(raw))+chunk(b"IEND",b""))

media = root / "media"
colors = [bytes.fromhex(c) for c in ("16354b","237983","82bfba","f4bf72","faedd6")]
pixels = [b"".join(colors[(x+y//2)//42%5] for x in range(320)) for y in range(128)]
(media/"bands.png").write_bytes(png(320,128,b"".join(b"\0"+row for row in pixels)))
(media/"oversized.png").write_bytes(png(8001,5000,b""))
(media/"corrupt.jpg").write_bytes(b"\xff\xd8broken")
if not (media/"shore.jpg").exists():
    subprocess.run(["cjpeg","-quality","88","-outfile",str(media/"shore.jpg")],
                   input=b"P6\n320 128\n255\n"+b"".join(pixels),check=True)
with (root/"manifest.tsv").open("w") as out:
    print("path\tseed\tbytes\tlines\tmax_chars\tsha256",file=out)
    for path in sorted(root.rglob("*")):
        if not path.is_file() or path.suffix==".tsv":continue
        data=path.read_bytes()
        try:
            lines=data.decode("utf-8-sig").splitlines()
            metrics=f"{len(lines)}\t{max(map(len,lines),default=0)}"
        except UnicodeDecodeError:
            metrics="-\t-"
        print(f"{path.relative_to(root)}\t{seed}\t{len(data)}\t{metrics}\t{hashlib.sha256(data).hexdigest()}",file=out)
