#!/usr/bin/env python3
"""Hakkında penceresindeki üçüncü taraf lisans listesini üretir (P12).

Rust: `cargo metadata` çözümünde akis-desktop'tan normal bağımlılık kenarlarıyla (geliştirme ve
derleme bağımlılıkları hariç, tüm platformlar) ulaşılan paketler. JavaScript:
`apps/desktop/package.json` içindeki `dependencies` ve onların `node_modules` altındaki çalışma
bağımlılıkları. Çıktı `apps/desktop/src/help/lisanslar.json`; bağımlılık değişince yeniden
çalıştırın:

    python3 scripts/licenses.py
"""

import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DESKTOP = ROOT / "apps" / "desktop"
OUT = DESKTOP / "src" / "help" / "lisanslar.json"
OWN = {"akis-desktop", "akis-core", "akis-cli", "akis-lab"}


def rust():
    meta = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked"],
            cwd=ROOT,
            check=True,
            capture_output=True,
        ).stdout
    )
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    start = next(p["id"] for p in meta["packages"] if p["name"] == "akis-desktop")
    seen, stack = set(), [start]
    while stack:
        i = stack.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):
                stack.append(d["pkg"])
    out = []
    for i in seen:
        p = pkgs[i]
        if p["name"] in OWN:
            continue
        out.append({"n": p["name"], "v": p["version"], "l": p.get("license") or "belirtilmemiş", "k": "rust"})
    return out


def npm():
    mods = DESKTOP / "node_modules"
    root = json.loads((DESKTOP / "package.json").read_text(encoding="utf-8"))
    seen, out = set(), []
    stack = list(root.get("dependencies", {}))
    while stack:
        name = stack.pop()
        if name in seen:
            continue
        seen.add(name)
        f = mods / name / "package.json"
        if not f.is_file():
            continue
        p = json.loads(f.read_text(encoding="utf-8"))
        lic = p.get("license")
        if isinstance(lic, dict):
            lic = lic.get("type")
        out.append({"n": name, "v": p.get("version", ""), "l": lic or "belirtilmemiş", "k": "npm"})
        stack.extend(p.get("dependencies", {}))
    return out


def main():
    items = sorted(rust() + npm(), key=lambda x: (x["n"].lower(), x["v"], x["k"]))
    OUT.write_text(json.dumps(items, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
    print(f"{len(items)} paket -> {OUT.relative_to(ROOT)}", file=sys.stderr)


if __name__ == "__main__":
    main()
