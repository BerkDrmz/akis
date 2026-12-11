#!/usr/bin/env python3
"""Akış tedarik zinciri şeffaflığı aracı (§13 #28).

- `Cargo.lock` ve `apps/desktop/package-lock.json` üzerinden sıfır dış bağımlılıkla
  CycloneDX 1.5 JSON SBOM üretir (`pkg:cargo/...` ve `pkg:npm/...` PURL + özetler).
- `--verify` ile mevcut SBOM'un kilit dosyalarıyla güncel olduğunu denetler.
- `--slsa-provenance` ile bir derleme çıktısı için in-toto / SLSA v1.0 provenance beyanı üretir.

Kullanım:
    python3 -I scripts/sbom.py --out docs/sbom.cdx.json
    python3 -I scripts/sbom.py --verify docs/sbom.cdx.json
    python3 -I scripts/sbom.py --slsa-provenance target/release/akis --out akis.intoto.jsonl
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            b = f.read(1 << 20)
            if not b:
                break
            h.update(b)
    return h.hexdigest()


def parse_cargo_lock(path: Path) -> list[dict]:
    if not path.is_file():
        return []
    text = path.read_text(encoding="utf-8")
    blocks = text.split("[[package]]")
    components: list[dict] = []
    for blk in blocks[1:]:
        name_m = re.search(r'^name\s*=\s*"([^"]+)"', blk, re.M)
        ver_m = re.search(r'^version\s*=\s*"([^"]+)"', blk, re.M)
        if not (name_m and ver_m):
            continue
        name = name_m.group(1)
        version = ver_m.group(1)
        src_m = re.search(r'^source\s*=\s*"([^"]+)"', blk, re.M)
        chk_m = re.search(r'^checksum\s*=\s*"([^"]+)"', blk, re.M)
        if not src_m:
            # Workspace iç paketi; SBOM'da ayrıca üst uygulama bileşeni olarak yer alır.
            continue
        comp: dict = {
            "type": "library",
            "name": name,
            "version": version,
            "purl": f"pkg:cargo/{name}@{version}",
            "scope": "required",
        }
        if chk_m:
            comp["hashes"] = [{"alg": "SHA-256", "content": chk_m.group(1)}]
        components.append(comp)
    components.sort(key=lambda c: (c["name"], c["version"]))
    return components


def parse_npm_lock(path: Path) -> list[dict]:
    if not path.is_file():
        return []
    data = json.loads(path.read_text(encoding="utf-8"))
    packages = data.get("packages", {})
    seen: set[tuple[str, str]] = set()
    components: list[dict] = []
    for pkg_path, meta in packages.items():
        if not pkg_path or not isinstance(meta, dict):
            continue
        version = meta.get("version")
        if not version:
            continue
        # "node_modules/@scope/pkg" -> "@scope/pkg"
        idx = pkg_path.rfind("node_modules/")
        name = pkg_path[idx + len("node_modules/") :] if idx >= 0 else pkg_path
        key = (name, version)
        if key in seen:
            continue
        seen.add(key)
        encoded_name = name.replace("@", "%40")
        comp: dict = {
            "type": "library",
            "name": name,
            "version": version,
            "purl": f"pkg:npm/{encoded_name}@{version}",
            "scope": "optional" if meta.get("dev") else "required",
        }
        integrity = meta.get("integrity")
        if isinstance(integrity, str) and "-" in integrity:
            alg_raw, b64 = integrity.split("-", 1)
            alg_map = {"sha512": "SHA-512", "sha384": "SHA-384", "sha256": "SHA-256"}
            if alg_raw in alg_map:
                try:
                    hex_digest = base64.b64decode(b64).hex()
                    comp["hashes"] = [{"alg": alg_map[alg_raw], "content": hex_digest}]
                except Exception:
                    pass
        if isinstance(meta.get("license"), str):
            comp["licenses"] = [{"license": {"id": meta["license"]}}]
        components.append(comp)
    components.sort(key=lambda c: (c["name"], c["version"]))
    return components


def workspace_version() -> str:
    cargo_toml = ROOT / "Cargo.toml"
    if cargo_toml.is_file():
        m = re.search(r'^version\s*=\s*"([^"]+)"', cargo_toml.read_text(encoding="utf-8"), re.M)
        if m:
            return m.group(1)
    return "0.8.0-dev"


def build_cyclonedx(deterministic_ts: str | None = None) -> dict:
    cargo_comps = parse_cargo_lock(ROOT / "Cargo.lock")
    npm_comps = parse_npm_lock(ROOT / "apps/desktop/package-lock.json")
    all_comps = cargo_comps + npm_comps
    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    if deterministic_ts:
        ts = deterministic_ts
    elif epoch and epoch.isdigit():
        ts = datetime.fromtimestamp(int(epoch), tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    else:
        ts = "1970-01-01T00:00:00Z"

    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "timestamp": ts,
            "tools": {
                "components": [
                    {
                        "type": "application",
                        "name": "akis-sbom",
                        "version": "1.0.0",
                    }
                ]
            },
            "component": {
                "type": "application",
                "name": "akis",
                "version": workspace_version(),
                "purl": f"pkg:generic/akis@{workspace_version()}",
                "description": "Akış çok platformlu indirme yöneticisi",
            },
        },
        "components": all_comps,
        "properties": [
            {"name": "akis:cargo_components", "value": str(len(cargo_comps))},
            {"name": "akis:npm_components", "value": str(len(npm_comps))},
        ],
    }


def build_slsa_provenance(artifact: Path, sbom_path: Path | None) -> dict:
    if not artifact.is_file():
        raise FileNotFoundError(f"Derleme çıktısı bulunamadı: {artifact}")
    digest = sha256_file(artifact)
    deps = []
    if sbom_path and sbom_path.is_file():
        deps.append(
            {
                "uri": sbom_path.name,
                "digest": {"sha256": sha256_file(sbom_path)},
                "mediaType": "application/vnd.cyclonedx+json",
            }
        )
    cargo_lock = ROOT / "Cargo.lock"
    if cargo_lock.is_file():
        deps.append({"uri": "Cargo.lock", "digest": {"sha256": sha256_file(cargo_lock)}})
    return {
        "_type": "https://in-toto.io/Statement/v1",
        "subject": [
            {
                "name": artifact.name,
                "digest": {"sha256": digest},
            }
        ],
        "predicateType": "https://slsa.dev/provenance/v1",
        "predicate": {
            "buildDefinition": {
                "buildType": "https://akis.dev/reproducible-build/v1",
                "externalParameters": {
                    "repository": os.environ.get("GITHUB_REPOSITORY", "local/akis"),
                    "ref": os.environ.get("GITHUB_REF", "refs/heads/rust-tauri"),
                    "source_date_epoch": os.environ.get("SOURCE_DATE_EPOCH", "0"),
                },
                "resolvedDependencies": deps,
            },
            "runDetails": {
                "builder": {
                    "id": os.environ.get("GITHUB_WORKFLOW_REF", "local-reproducible-builder"),
                },
                "metadata": {
                    "invocationId": os.environ.get("GITHUB_RUN_ID", "local"),
                },
            },
        },
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Akış CycloneDX 1.5 SBOM ve SLSA v1.0 Provenance aracı (§13 #28)")
    ap.add_argument("--out", type=Path, default=None, help="Çıktı JSON dosyası")
    ap.add_argument("--verify", type=Path, default=None, help="Mevcut SBOM dosyasını kilit dosyalarıyla karşılaştır")
    ap.add_argument("--slsa-provenance", type=Path, default=None, help="SLSA v1.0 provenance üretilecek ikili/paket")
    ap.add_argument("--sbom", type=Path, default=None, help="Provenance içine bağlanacak SBOM dosyası")
    args = ap.parse_args()

    if args.slsa_provenance:
        prov = build_slsa_provenance(args.slsa_provenance, args.sbom)
        text = json.dumps(prov, ensure_ascii=False, indent=2) + "\n"
        if args.out:
            args.out.parent.mkdir(parents=True, exist_ok=True)
            args.out.write_text(text, encoding="utf-8")
            print(f"SLSA v1.0 provenance yazıldı: {args.out}")
        else:
            print(text, end="")
        return 0

    sbom = build_cyclonedx()
    rendered = json.dumps(sbom, ensure_ascii=False, indent=2) + "\n"

    if args.verify:
        if not args.verify.is_file():
            sys.stderr.write(f"SBOM dosyası bulunamadı: {args.verify}\n")
            return 1
        existing = json.loads(args.verify.read_text(encoding="utf-8"))
        if existing.get("components") != sbom["components"]:
            sys.stderr.write("SBOM kilit dosyalarıyla uyuşmuyor! `python3 -I scripts/sbom.py --out ...` çalıştırın.\n")
            return 1
        print(f"SBOM doğrulandı: {len(sbom['components'])} bileşen (Cargo + npm).")
        return 0

    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(rendered, encoding="utf-8")
        print(f"CycloneDX 1.5 SBOM yazıldı: {args.out} ({len(sbom['components'])} bileşen)")
    else:
        print(rendered, end="")
    return 0


if __name__ == "__main__":
    sys.exit(main())
