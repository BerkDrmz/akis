#!/usr/bin/env python3
"""Akış dağıtım paketleri (P05). Yalnızca Python standart kitaplığını kullanır.

`npx tauri build --target <üçlü>` (ve isteğe bağlı `cargo build --release -p akis-cli --target <üçlü>`)
sonrasında çalışır; Tauri'nin ürettiği kurulum paketlerini tek adlandırmayla `--out` klasörüne
toplar, eksik biçimleri üretir ve `SHA256SUMS.txt` yazar.

    python3 scripts/package.py paketle --target x86_64-pc-windows-msvc
    python3 scripts/package.py winget --url-base https://ornek.org/surumler/0.8.0 --license MIT

Üretilenler (`<s>` sürüm, `<m>` mimari: x64, arm64, x86, universal):
- Windows: `Akis-<s>-windows-<m>-setup.exe` (Tauri NSIS; kullanıcı ya da tüm makine),
  `Akis-<s>-windows-<m>.zip`, `Akis-<s>-windows-<m>-tasinabilir.zip` (yanında `akis-data`, P04).
- Linux: `.deb`, `.rpm`, `.AppImage` (Tauri) ve `Akis-<s>-linux-<m>.tar.gz`.
- macOS: `Akis-<s>-macos-<m>.dmg` (Tauri).
- `winget`: `--out` klasöründeki Windows kurulumlarından WinGet bildirimleri.
- `latest`: imzalı güncelleme dosyalarından (`*.sig`, P06) güncelleyicinin okuduğu `latest.json`.
  İmzalı dosyalar `bundle.createUpdaterArtifacts` ve `TAURI_SIGNING_PRIVATE_KEY` ile üretilir:
  macOS `.app.tar.gz`, Windows NSIS kurulumu, Linux AppImage.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import shutil
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONF = ROOT / "apps/desktop/src-tauri/tauri.conf.json"
ICONS = ROOT / "apps/desktop/src-tauri/icons"
SUMS = "SHA256SUMS.txt"

ARCH = {"x86_64": "x64", "aarch64": "arm64", "i686": "x86", "universal": "universal"}

PORTABLE_NOTE = """Akış — taşınabilir kip

Bu klasör (akis-data) Akis.exe'nin yanında durdukça bütün veriler buraya yazılır:
veritabanı, varsayılan indirme klasörü (İndirilenler) ve önbellek. Bilgisayarda iz kalmaz.

- Site parolaları bilgisayara kaydedilmez; Akış kapanınca unutulur.
- Oturum açılışında başlatma bu kipte kullanılamaz.
- Klasörü silerseniz ya da başka yere taşırsanız Akış normal kurulum gibi çalışır.
"""

ARCHIVE_NOTE = """Akış {version}

Akis{exe}       Masaüstü uygulaması
akis-cli{exe}   Komut satırı (varsa)

Taşınabilir kip: programın yanına "akis-data" adlı bir klasör oluşturursanız bütün veriler
oraya yazılır (USB bellek senaryosu).
"""

DESKTOP = """[Desktop Entry]
Type=Application
Name=Akış
Comment=İndirme yöneticisi
Exec=akis-desktop %U
Icon=akis
Terminal=false
Categories=Network;FileTransfer;
"""


def version() -> str:
    return json.loads(CONF.read_text(encoding="utf-8"))["version"]


def platform_of(target: str) -> tuple[str, str]:
    """`x86_64-pc-windows-msvc` → ("windows", "x64")."""
    head = target.split("-", 1)[0]
    if head not in ARCH:
        sys.exit(f"bilinmeyen mimari: {target}")
    if "windows" in target:
        os_name = "windows"
    elif "apple" in target:
        os_name = "macos"
    elif "linux" in target:
        os_name = "linux"
    else:
        sys.exit(f"bilinmeyen işletim sistemi: {target}")
    return os_name, ARCH[head]


def one(folder: Path, pattern: str) -> Path | None:
    found = sorted(folder.glob(pattern)) if folder.is_dir() else []
    if len(found) > 1:
        sys.exit(f"{folder} içinde birden çok {pattern} var; eski derlemeleri temizleyin")
    return found[0] if found else None


def copy(src: Path | None, dest: Path, made: list[Path]) -> None:
    if src is None:
        return
    shutil.copy2(src, dest)
    made.append(dest)
    sig = src.with_name(src.name + ".sig")
    if sig.is_file():
        shutil.copy2(sig, dest.with_name(dest.name + ".sig"))
        made.append(dest.with_name(dest.name + ".sig"))


def zip_tree(dest: Path, files: dict[str, bytes | Path], dirs: tuple[str, ...] = ()) -> None:
    with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for d in dirs:
            z.writestr(zipfile.ZipInfo(d.rstrip("/") + "/"), b"")
        for name, src in files.items():
            if isinstance(src, Path):
                z.write(src, name)
            else:
                z.writestr(name, src)


def tar_tree(dest: Path, files: dict[str, bytes | Path], executable: set[str]) -> None:
    with tarfile.open(dest, "w:gz") as t:
        for name, src in files.items():
            data = src.read_bytes() if isinstance(src, Path) else src
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = 0o755 if name in executable else 0o644
            info.mtime = 0
            t.addfile(info, io.BytesIO(data))


def package(args: argparse.Namespace) -> None:
    os_name, arch = platform_of(args.target)
    v = version()
    release = Path(args.target_dir) / args.target / "release"
    bundle = release / "bundle"
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    stem = f"Akis-{v}-{os_name}-{arch}"
    made: list[Path] = []

    if os_name == "windows":
        copy(one(bundle / "nsis", "*-setup.exe"), out / f"{stem}-setup.exe", made)
        gui = release / "akis-desktop.exe"
        if not gui.is_file():
            sys.exit(f"{gui} yok; önce `npx tauri build --target {args.target}` çalıştırın")
        files: dict[str, bytes | Path] = {"Akis/Akis.exe": gui}
        cli = release / "akis.exe"
        if cli.is_file():
            files["Akis/akis-cli.exe"] = cli
        files["Akis/BENIOKU.txt"] = ARCHIVE_NOTE.format(version=v, exe=".exe").encode()
        zip_tree(out / f"{stem}.zip", files)
        made.append(out / f"{stem}.zip")
        files["Akis/akis-data/BENIOKU.txt"] = PORTABLE_NOTE.encode()
        zip_tree(out / f"{stem}-tasinabilir.zip", files, dirs=("Akis/akis-data",))
        made.append(out / f"{stem}-tasinabilir.zip")
    elif os_name == "linux":
        copy(one(bundle / "deb", "*.deb"), out / f"{stem}.deb", made)
        copy(one(bundle / "rpm", "*.rpm"), out / f"{stem}.rpm", made)
        copy(one(bundle / "appimage", "*.AppImage"), out / f"{stem}.AppImage", made)
        gui = release / "akis-desktop"
        if not gui.is_file():
            sys.exit(f"{gui} yok; önce `npx tauri build --target {args.target}` çalıştırın")
        top = f"akis-{v}"
        files = {f"{top}/akis-desktop": gui}
        executable = {f"{top}/akis-desktop"}
        cli = release / "akis"
        if cli.is_file():
            files[f"{top}/akis-cli"] = cli
            executable.add(f"{top}/akis-cli")
        files[f"{top}/akis.desktop"] = DESKTOP.encode()
        files[f"{top}/akis.png"] = ICONS / "128x128@2x.png"
        files[f"{top}/BENIOKU.txt"] = (
            ARCHIVE_NOTE.format(version=v, exe="").replace("Akis ", "akis-desktop ", 1).encode()
        )
        tar_tree(out / f"{stem}.tar.gz", files, executable)
        made.append(out / f"{stem}.tar.gz")
    else:
        dmg = one(bundle / "dmg", "*.dmg")
        if dmg is None:
            sys.exit(f"{bundle / 'dmg'} içinde DMG yok; `--bundles app,dmg` ile derleyin")
        copy(dmg, out / f"{stem}.dmg", made)
        # Güncelleyici için imzalı arşiv (yalnızca imzayla birlikte işe yarar).
        tgz = one(bundle / "macos", "*.app.tar.gz")
        if tgz is not None and tgz.with_name(tgz.name + ".sig").is_file():
            copy(tgz, out / f"{stem}.app.tar.gz", made)

    write_sums(out)
    for p in made:
        print(p)


def sha256(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def write_sums(out: Path) -> None:
    lines = [
        f"{sha256(p)}  {p.name}\n"
        for p in sorted(out.iterdir())
        if p.is_file() and p.name != SUMS and not p.name.startswith(".")
    ]
    (out / SUMS).write_text("".join(lines), encoding="utf-8")


def q(s: str) -> str:
    return json.dumps(s, ensure_ascii=False)


def winget(args: argparse.Namespace) -> None:
    v = version()
    out = Path(args.out)
    setups = sorted(out.glob(f"Akis-{v}-windows-*-setup.exe"))
    if not setups:
        sys.exit(f"{out} içinde Akis-{v}-windows-*-setup.exe yok")
    if "." not in args.id:
        sys.exit("--id 'Yayıncı.Ad' biçiminde olmalı")
    publisher, name = args.id.split(".", 1)
    folder = out / "winget/manifests" / publisher[0].lower() / publisher / name / v
    folder.mkdir(parents=True, exist_ok=True)
    mv = "1.9.0"
    schema = "# yaml-language-server: $schema=https://aka.ms/winget-manifest.{}." + mv + ".schema.json\n"
    base = args.url_base.rstrip("/")
    installers = ""
    for s in setups:
        arch = s.name.removeprefix(f"Akis-{v}-windows-").removesuffix("-setup.exe")
        installers += (
            f"  - Architecture: {arch}\n"
            f"    InstallerUrl: {q(base + '/' + s.name)}\n"
            f"    InstallerSha256: {sha256(s).upper()}\n"
        )
    files = {
        f"{args.id}.yaml": schema.format("version")
        + f"PackageIdentifier: {args.id}\nPackageVersion: {v}\nDefaultLocale: tr-TR\n"
        + f"ManifestType: version\nManifestVersion: {mv}\n",
        f"{args.id}.installer.yaml": schema.format("installer")
        + f"PackageIdentifier: {args.id}\nPackageVersion: {v}\nInstallerType: nullsoft\n"
        + "UpgradeBehavior: install\nMinimumOSVersion: 10.0.17763.0\nInstallers:\n"
        + installers
        + f"ManifestType: installer\nManifestVersion: {mv}\n",
        f"{args.id}.locale.tr-TR.yaml": schema.format("defaultLocale")
        + f"PackageIdentifier: {args.id}\nPackageVersion: {v}\nPackageLocale: tr-TR\n"
        + f"Publisher: {q(args.publisher)}\nPackageName: Akış\nLicense: {q(args.license)}\n"
        + "ShortDescription: İndirme yöneticisi\n"
        + "Tags:\n  - indirme\n  - download-manager\n"
        + f"ManifestType: defaultLocale\nManifestVersion: {mv}\n",
    }
    for n, text in files.items():
        (folder / n).write_text(text, encoding="utf-8")
        print(folder / n)


# Güncellenebilir dosya uzantısı → `latest.json` platform anahtarının işletim sistemi kısmı.
UPDATABLE = {".app.tar.gz": "darwin", "-setup.exe": "windows", ".AppImage": "linux"}
UP_ARCH = {"x64": ["x86_64"], "arm64": ["aarch64"], "x86": ["i686"], "universal": ["aarch64", "x86_64"]}


def latest(args: argparse.Namespace) -> None:
    v = args.version or version()
    out = Path(args.out)
    base = args.url_base.rstrip("/")
    platforms: dict[str, dict[str, str]] = {}
    for sig in sorted(out.glob(f"Akis-{v}-*.sig")):
        name = sig.name.removesuffix(".sig")
        ext = next((e for e in UPDATABLE if name.endswith(e)), None)
        if ext is None:
            continue
        _, arch = name.removesuffix(ext).removeprefix(f"Akis-{v}-").split("-", 1)
        for a in UP_ARCH.get(arch, []):
            platforms[f"{UPDATABLE[ext]}-{a}"] = {
                "signature": sig.read_text(encoding="utf-8").strip(),
                "url": f"{base}/{name}",
            }
    if not platforms:
        sys.exit(f"{out} içinde Akis-{v}-*.sig yok; createUpdaterArtifacts ve imza anahtarıyla derleyin")
    doc = {"version": v, "platforms": platforms}
    if args.notes:
        doc["notes"] = Path(args.notes).read_text(encoding="utf-8").strip()
    if args.date:
        doc["pub_date"] = args.date
    dest = out / "latest.json"
    dest.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(dest)
    for k in sorted(platforms):
        print(f"  {k}")


def main() -> None:
    p = argparse.ArgumentParser(description="Akış dağıtım paketleri (P05)")
    sub = p.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("paketle", help="derlenmiş hedefi paketle")
    a.add_argument("--target", required=True, help="Rust hedef üçlüsü, ör. x86_64-pc-windows-msvc")
    a.add_argument("--target-dir", default=str(ROOT / "target"))
    a.add_argument("--out", default=str(ROOT / "target/paketler"))
    a.set_defaults(func=package)
    w = sub.add_parser("winget", help="Windows kurulumlarından WinGet bildirimleri üret")
    w.add_argument("--url-base", required=True, help="kurulum dosyalarının yayımlandığı adres")
    w.add_argument("--license", required=True)
    w.add_argument("--id", default="Akis.Akis", help="Yayıncı.Ad")
    w.add_argument("--publisher", default="Akış")
    w.add_argument("--out", default=str(ROOT / "target/paketler"))
    w.set_defaults(func=winget)
    lt = sub.add_parser("latest", help="imzalı güncelleme dosyalarından latest.json üret (P06)")
    lt.add_argument("--url-base", required=True, help="dosyaların yayımlandığı https adresi")
    lt.add_argument("--notes", help="sürüm notları dosyası (düz metin)")
    lt.add_argument("--date", help="yayın zamanı, RFC 3339 (ör. 2026-12-09T12:00:00Z)")
    lt.add_argument("--version", help="dosya adlarındaki sürüm (varsayılan tauri.conf.json)")
    lt.add_argument("--out", default=str(ROOT / "target/paketler"))
    lt.set_defaults(func=latest)
    args = p.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
