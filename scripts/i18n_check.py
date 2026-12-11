#!/usr/bin/env python3
"""Akış topluluk çeviri ve RTL doğrulayıcısı (§13 #35).

Kontroller:
1. `apps/desktop/src/locales/catalog.json` içindeki RTL dilleri (`ar`, `fa`, `he`, `ur`) doğru
   `dir: "rtl"` etiketine sahip mi?
2. Kaynak dil (`tr.json`) ile diğer JSON çevirilerinde eksik anahtar, fazlalık anahtar veya
   yer tutucu (`{count}` vb.) uyuşmazlığı var mı?
3. `origin: "machine"` olarak işaretli ama `reviewed: false` dizeleri raporlar (yayına yalnızca
   insan gözden geçirmesinden geçmiş dizeler girer).
4. Android `values/strings.xml` ve `values-tr/strings.xml` anahtar eşliğini doğrular.
"""

from __future__ import annotations

import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCALES_DIR = ROOT / "apps/desktop/src/locales"
RTL_CODES = {"ar", "fa", "he", "ur", "yi", "ps", "sd"}
PLACEHOLDER_RE = re.compile(r"\{[a-zA-Z0-9_]+\}")


def check_catalog() -> list[str]:
    errs: list[str] = []
    cat_path = LOCALES_DIR / "catalog.json"
    if not cat_path.is_file():
        return [f"Katalog eksik: {cat_path}"]
    cat = json.loads(cat_path.read_text(encoding="utf-8"))
    for loc in cat.get("locales", []):
        code = loc.get("code", "")
        base = code.split("-")[0]
        expected_dir = "rtl" if base in RTL_CODES else "ltr"
        if loc.get("dir") != expected_dir:
            errs.append(f"Dil `{code}` yönü `{loc.get('dir')}`, beklenen `{expected_dir}`.")
    return errs


def check_desktop_locales() -> tuple[list[str], dict]:
    errs: list[str] = []
    src_path = LOCALES_DIR / "tr.json"
    src = json.loads(src_path.read_text(encoding="utf-8"))
    src_keys = {k: v for k, v in src.items() if k != "_meta"}
    stats: dict[str, dict] = {}

    for path in sorted(LOCALES_DIR.glob("*.json")):
        if path.name == "catalog.json":
            continue
        code = path.stem
        data = json.loads(path.read_text(encoding="utf-8"))
        entries = {k: v for k, v in data.items() if k != "_meta"}

        missing = sorted(set(src_keys) - set(entries))
        extra = sorted(set(entries) - set(src_keys))
        if missing:
            errs.append(f"{code}: eksik anahtarlar: {', '.join(missing)}")
        if extra:
            errs.append(f"{code}: tanımsız anahtarlar: {', '.join(extra)}")

        reviewed = 0
        machine_unreviewed = 0
        for k, src_item in src_keys.items():
            if k not in entries:
                continue
            item = entries[k]
            s_ph = sorted(PLACEHOLDER_RE.findall(src_item["text"]))
            t_ph = sorted(PLACEHOLDER_RE.findall(item["text"]))
            if s_ph != t_ph:
                errs.append(f"{code}.{k}: yer tutucu uyuşmazlığı ({t_ph} != {s_ph})")
            if item.get("reviewed"):
                reviewed += 1
            elif item.get("origin") == "machine":
                machine_unreviewed += 1

        stats[code] = {
            "total": len(src_keys),
            "translated": len(entries),
            "human_reviewed": reviewed,
            "machine_unreviewed": machine_unreviewed,
        }
    return errs, stats


def check_android_strings() -> list[str]:
    errs: list[str] = []
    en_xml = ROOT / "apps/android/app/src/main/res/values/strings.xml"
    tr_xml = ROOT / "apps/android/app/src/main/res/values-tr/strings.xml"
    if not (en_xml.is_file() and tr_xml.is_file()):
        return errs
    en_keys = {el.attrib["name"] for el in ET.parse(en_xml).getroot().findall("string") if "name" in el.attrib}
    tr_keys = {el.attrib["name"] for el in ET.parse(tr_xml).getroot().findall("string") if "name" in el.attrib}
    missing_tr = sorted(en_keys - tr_keys)
    missing_en = sorted(tr_keys - en_keys)
    if missing_tr:
        errs.append(f"Android values-tr eksik anahtarlar: {', '.join(missing_tr)}")
    if missing_en:
        errs.append(f"Android values (en) eksik anahtarlar: {', '.join(missing_en)}")
    return errs


def main() -> int:
    errors = check_catalog()
    d_errs, stats = check_desktop_locales()
    errors.extend(d_errs)
    errors.extend(check_android_strings())

    for code, s in stats.items():
        print(
            f"  [{code}] {s['translated']}/{s['total']} çevrildi · "
            f"{s['human_reviewed']} insan onaylı · {s['machine_unreviewed']} gözden geçirilmemiş makine"
        )
    if errors:
        for e in errors:
            sys.stderr.write(f"HATA: {e}\n")
        return 1
    print("Tüm çeviri, yer tutucu, RTL ve Android anahtar denetimleri geçti.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
