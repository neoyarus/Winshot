"""Builds src/Winshot/Resources/Icons/phosphor.json.gz from the @phosphor-icons/core package.

Usage:  npm pack @phosphor-icons/core && tar xzf phosphor-icons-core-*.tgz
        python scripts/generate-icons.py <path-to-package>/assets

Output: {"regular": {name: pathData}, "fill": {name: pathData}} where pathData is a
WPF path-markup string (normalized, nonzero fill "F1 ...") in a 256x256 box.
Phosphor Icons are MIT licensed (https://github.com/phosphor-icons/core).
"""
import gzip
import json
import os
import re
import sys

TOKEN = re.compile(r"[MmLlHhVvCcSsQqTtAaZz]|[-+]?(?:\d*\.\d+|\d+\.?)(?:[eE][-+]?\d+)?")
PATH_D = re.compile(r'<path[^>]*\sd="([^"]+)"')


def normalize(d: str) -> str:
    out = []
    tokens = TOKEN.findall(d)
    i = 0
    cmd = None
    while i < len(tokens):
        t = tokens[i]
        if t.isalpha():
            cmd = t
            out.append(t)
            i += 1
            continue
        if cmd in ("A", "a"):
            # rx ry rot large sweep x y; flags may be glued ("01") in minified paths
            out.append(t)
            i += 1
            continue
        out.append(t)
        i += 1
    s = []
    prev_num = False
    for t in out:
        is_num = not t.isalpha()
        if s and (is_num and prev_num):
            s.append(",")
        elif s:
            s.append(" ")
        s.append(t)
        prev_num = is_num
    return "".join(s)


def load(folder: str, suffix: str):
    result = {}
    for fn in sorted(os.listdir(folder)):
        if not fn.endswith(".svg"):
            continue
        name = fn[:-4]
        if suffix and name.endswith(suffix):
            name = name[: -len(suffix)]
        with open(os.path.join(folder, fn), encoding="utf-8") as f:
            svg = f.read()
        paths = PATH_D.findall(svg)
        if not paths:
            continue
        result[name] = "F1 " + " ".join(normalize(p) for p in paths)
    return result


def main():
    assets = sys.argv[1]
    data = {"regular": load(os.path.join(assets, "regular"), ""), "fill": load(os.path.join(assets, "fill"), "-fill")}
    here = os.path.dirname(os.path.abspath(__file__))
    out = os.path.join(here, "..", "src", "Winshot", "Resources", "Icons", "phosphor.json.gz")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    raw = json.dumps(data, separators=(",", ":")).encode("utf-8")
    with gzip.open(out, "wb", compresslevel=9) as f:
        f.write(raw)
    print(f"{len(data['regular'])} regular, {len(data['fill'])} fill, {len(raw)} bytes raw -> {os.path.getsize(out)} bytes")


if __name__ == "__main__":
    main()
