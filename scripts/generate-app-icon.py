"""Renders Winshot's app icon (design "D2": original macshot blue, viewfinder brackets, W) to
assets/winshot-icon.svg, src/Winshot/Resources/Images/AppIcon256.png and AppIcon.ico.

Small sizes (<= 32 px) use heavier strokes so the brackets and W stay legible.
Rasterizes with headless Microsoft Edge (transparent background). Usage: python scripts/generate-app-icon.py
"""
import os
import struct
import subprocess
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"


def icon_svg(bracket=34, w=70, size=None):
    dims = f' width="{size}" height="{size}"' if size else ''
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024"{dims}>
  <defs>
    <linearGradient id="bg" gradientUnits="userSpaceOnUse" x1="512" y1="884" x2="512" y2="141">
      <stop offset="0" stop-color="#211BEF"/>
      <stop offset="1" stop-color="#3D7CFB"/>
    </linearGradient>
  </defs>
  <rect x="100" y="100" width="824" height="824" rx="190" fill="url(#bg)"/>
  <g fill="none" stroke="#fff" stroke-width="{bracket}" stroke-linecap="round" stroke-linejoin="round" opacity="0.92">
    <path d="M236 372 V300 Q236 236 300 236 H372"/>
    <path d="M652 236 H724 Q788 236 788 300 V372"/>
    <path d="M788 652 V724 Q788 788 724 788 H652"/>
    <path d="M372 788 H300 Q236 788 236 724 V652"/>
  </g>
  <path d="M342 404 L428 628 L512 470 L596 628 L682 404" fill="none" stroke="#fff" stroke-width="{w}"
        stroke-linecap="round" stroke-linejoin="round"/>
</svg>'''


def stroke_for(size):
    if size <= 16:
        return 72, 104
    if size <= 24:
        return 60, 96
    if size <= 32:
        return 48, 86
    return 34, 70


def render(size, tmp):
    bracket, w = stroke_for(size)
    page = os.path.join(tmp, f"icon{size}.html")
    out = os.path.join(tmp, f"icon{size}.png")
    with open(page, "w", encoding="utf-8") as f:
        f.write(f'<!doctype html><html><head><style>html,body{{margin:0;background:transparent;overflow:hidden}}'
                f'svg{{display:block}}</style></head><body>{icon_svg(bracket, w, size)}</body></html>')
    subprocess.run([EDGE, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
                    "--default-background-color=00000000", f"--window-size={size},{size}",
                    f"--screenshot={out}", "file:///" + page.replace("\\", "/")],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60)
    with open(out, "rb") as f:
        return f.read()


def write_ico(path, images):
    # ICO with PNG-compressed entries (supported since Windows Vista).
    count = len(images)
    header = struct.pack("<HHH", 0, 1, count)
    offset = 6 + 16 * count
    entries, blobs = b"", b""
    for size, png in images:
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset)
        blobs += png
        offset += len(png)
    with open(path, "wb") as f:
        f.write(header + entries + blobs)


def main():
    os.makedirs(os.path.join(ROOT, "assets"), exist_ok=True)
    with open(os.path.join(ROOT, "assets", "winshot-icon.svg"), "w", encoding="utf-8") as f:
        f.write(icon_svg())
    with tempfile.TemporaryDirectory() as tmp:
        sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
        images = [(s, render(s, tmp)) for s in sizes]
        images_dir = os.path.join(ROOT, "src", "Winshot", "Resources", "Images")
        write_ico(os.path.join(images_dir, "AppIcon.ico"), images)
        with open(os.path.join(images_dir, "AppIcon256.png"), "wb") as f:
            f.write(dict(images)[256])
        preview = os.path.join(ROOT, "assets", "winshot-icon-preview")
        os.makedirs(preview, exist_ok=True)
        for s, png in images:
            with open(os.path.join(preview, f"{s}.png"), "wb") as f:
                f.write(png)
    print("ok")


if __name__ == "__main__":
    main()
