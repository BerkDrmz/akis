#!/usr/bin/env python3
"""Akış performans bütçeleri ölçümü (docs/PERF.md). Şimdilik yalnızca macOS.

    python3 scripts/perf.py [--app Akış.app] [--items 10000] [--runs 5] [--idle 30] [--json çıktı.json]

Uygulamayı geçici bir veritabanıyla (AKIS_DB) ve AKIS_PERF ile başlatır; kullanıcının verisine
dokunmaz. Ağ isteği yapılmaz: sahte kayıtlar bitmiş ya da başarısız durumdadır.
Bütçelerden biri aşılırsa çıkış kodu 1'dir.
"""

import argparse
import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_APP = ROOT / "target/release/bundle/macos/Akış.app"
WEBKIT = r"com\.apple\.WebKit\.(WebContent|Networking|GPU)"

BUDGET = {
    "first_paint_ms": 500,
    "core_mb": 40,
    "total_mb": 150,
    "cpu_pct": 0.5,
    "fps": 58,
    "long_frames_pct": 1.0,
}


def now_ms():
    return time.time() * 1000


def pids(pattern):
    out = subprocess.run(["pgrep", "-f", pattern], capture_output=True, text=True).stdout
    return {int(p) for p in out.split()}


def footprint_mb(pid):
    out = subprocess.run(["footprint", "-p", str(pid)], capture_output=True, text=True).stdout
    m = re.search(r"Footprint:\s*([\d.]+)\s*(KB|MB|GB)", out)
    if not m:
        return None
    v = float(m.group(1))
    return {"KB": v / 1024, "MB": v, "GB": v * 1024}[m.group(2)]


def cpu_seconds(pid):
    out = subprocess.run(["ps", "-o", "cputime=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    if not out:
        return None
    # [[gg-]ss:]dd:ss.cc
    parts = out.split("-")
    days = int(parts[0]) if len(parts) == 2 else 0
    t = [float(x) for x in parts[-1].split(":")]
    secs = 0.0
    for x in t:
        secs = secs * 60 + x
    return days * 86400 + secs


class App:
    """Bir ölçüm süreci; stderr'deki AKIS_PERF satırlarını toplar."""

    def __init__(self, exe, env, mode):
        self.marks = {}
        self.cond = threading.Condition()
        self.before_webkit = pids(WEBKIT)
        e = dict(os.environ, **env, AKIS_PERF=mode)
        self.t0 = now_ms()
        self.proc = subprocess.Popen([str(exe)], env=e, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace")
        threading.Thread(target=self._read, daemon=True).start()
        # macOS 14+ kullanıcı başka uygulamadayken yeni açılan uygulamayı öne almaz; örtülü
        # pencerede WebKit kare üretmez ve ilk çizim hiç gerçekleşmez. Pencere görünür olmalı.
        threading.Thread(target=self._front, daemon=True).start()

    def _front(self):
        end = time.time() + 10
        while time.time() < end and self.proc.poll() is None:
            if bring_front(self.proc.pid):
                return
            time.sleep(0.05)

    def _read(self):
        for line in self.proc.stderr:
            if line.startswith("AKIS_PERF "):
                try:
                    m = json.loads(line[len("AKIS_PERF ") :])
                except ValueError:
                    continue
                with self.cond:
                    self.marks[m["name"]] = m
                    self.cond.notify_all()

    def wait(self, name, timeout):
        end = time.time() + timeout
        with self.cond:
            while name not in self.marks:
                left = end - time.time()
                if left <= 0 or self.proc.poll() is not None:
                    state = "kapandı" if self.proc.poll() is not None else "yanıt vermedi"
                    raise RuntimeError(f"'{name}' işareti gelmedi (süreç {state}; gelenler: {', '.join(self.marks) or 'yok'})")
                self.cond.wait(left)
            return self.marks[name]

    def since_start(self, name):
        return self.marks[name]["at_ms"] - self.t0

    def helpers(self):
        return sorted(pids(WEBKIT) - self.before_webkit)

    def stop(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()


def seed(db, items):
    env = dict(os.environ)
    subprocess.run(
        ["cargo", "run", "-q", "-p", "akis-core", "--release", "--example", "seed", "--", str(db), str(items)],
        cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL,
    )


def bring_front(pid):
    """Pencereyi öne getirir: macOS örtülü ya da arka plandaki WebView'de kareleri kısar."""
    script = f'tell application "System Events" to set frontmost of (first process whose unix id is {pid}) to true'
    return subprocess.run(["osascript", "-e", script], capture_output=True).returncode == 0


def measure_idle(exe, env, settle, idle):
    """İlk çizimden `settle` sn sonra `idle` sn boyunca bellek ve CPU (pencere önde)."""
    app = App(exe, env, "1")
    try:
        app.wait("first_paint", 30)
        front = bring_front(app.proc.pid)
        time.sleep(settle)
        procs = [app.proc.pid] + app.helpers()
        c0 = {p: cpu_seconds(p) for p in procs}
        t0 = time.time()
        time.sleep(idle)
        dt = time.time() - t0
        c1 = {p: cpu_seconds(p) for p in procs}
        mem = {p: footprint_mb(p) for p in procs}
        names = {}
        for p in procs:
            out = subprocess.run(["ps", "-o", "comm=", "-p", str(p)], capture_output=True, text=True).stdout.strip()
            names[p] = "çekirdek" if p == app.proc.pid else out.rsplit(".", 1)[-1]
        used = {p: c1[p] - c0[p] for p in procs if c0[p] is not None and c1[p] is not None}
        return {
            "window_front": front,
            "memory_mb": {names[p]: round(m, 1) for p, m in mem.items() if m is not None},
            "cpu_pct_by": {names[p]: round(u / dt * 100, 2) for p, u in used.items()},
            "core_mb": round(mem[app.proc.pid] or 0, 1),
            "total_mb": round(sum(m for m in mem.values() if m), 1),
            "cpu_pct": round(sum(used.values()) / dt * 100, 2),
        }
    finally:
        app.stop()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--app", type=Path, default=DEFAULT_APP)
    ap.add_argument("--items", type=int, default=10_000, help="başlangıç ve kaydırma için kayıt sayısı")
    ap.add_argument("--idle-items", type=int, default=1_000, help="boşta bellek ve CPU bütçesi için kayıt sayısı")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--idle", type=int, default=60, help="boşta ölçüm süresi (sn)")
    ap.add_argument("--settle", type=int, default=30, help="boşta ölçümden önce bekleme (sn)")
    ap.add_argument("--phases", default="start,idle,scroll", help="çalıştırılacak aşamalar, virgülle")
    ap.add_argument("--json", type=Path)
    a = ap.parse_args()

    if sys.platform != "darwin":
        sys.exit("şimdilik yalnızca macOS")
    exe = a.app / "Contents/MacOS/akis-desktop"
    if not exe.is_file():
        sys.exit(f"uygulama bulunamadı: {exe} (önce: npx tauri build --bundles app)")
    if pids(r"Contents/MacOS/akis-desktop"):
        # Tek örnek eklentisi yeni süreci çalışan Akış'a devreder; ölçüm yanlış olur.
        sys.exit("Akış çalışıyor; ölçümden önce kapatın.")

    tmp = Path(tempfile.mkdtemp(prefix="akis-perf-"))
    try:
        (tmp / "dl").mkdir()
        envs = {}
        for n in sorted({a.items, a.idle_items}):
            db = tmp / f"akis-{n}.db"
            print(f"{n} kayıtlık veritabanı hazırlanıyor…", flush=True)
            seed(db, n)
            envs[n] = {"AKIS_DB": str(db), "AKIS_DOWNLOADS": str(tmp / "dl")}
        env = envs[a.items]
        res = {"items": a.items, "idle_items": a.idle_items, "app": str(a.app)}
        phases = {x.strip() for x in a.phases.split(",") if x.strip()}
        checks = []

        # 1. Başlangıç: süreç başlatılmasından ilk anlamlı çizime (satırlar boyandı).
        if "start" in phases:
            paints, mains = [], []
            for i in range(a.runs):
                app = App(exe, env, "1")
                try:
                    fp = app.wait("first_paint", 30)
                    paints.append(app.since_start("first_paint"))
                    mains.append(app.since_start("main"))
                    if i == 0:
                        res["rows_painted"] = fp["data"]["rows"]
                finally:
                    app.stop()
                time.sleep(1)
            res["first_paint_ms"] = {"first": round(paints[0]), "median": round(statistics.median(paints)), "max": round(max(paints)), "runs": [round(p) for p in paints]}
            res["exec_to_main_ms"] = round(statistics.median(mains))
            print(f"ilk çizim ({a.items} kayıt): ilk {paints[0]:.0f} ms, ortanca {statistics.median(paints):.0f} ms", flush=True)
            checks.append((f"İlk anlamlı çizim, {a.items} kayıt (ortanca)", res["first_paint_ms"]["median"], "≤", BUDGET["first_paint_ms"], "ms"))

        # 2. Boşta bellek ve CPU: bütçe --idle-items ile; --items ayrıca bilgi olarak.
        idle = {}
        if "idle" in phases:
            for n in [a.idle_items] + ([a.items] if a.items != a.idle_items else []):
                idle[n] = measure_idle(exe, envs[n], a.settle, a.idle)
                r = idle[n]
                print(f"boşta ({n} kayıt): çekirdek {r['core_mb']} MB, toplam {r['total_mb']} MB, CPU %{r['cpu_pct']}", flush=True)
                time.sleep(1)
            res["idle"] = {str(n): r for n, r in idle.items()}
            b = idle[a.idle_items]
            checks += [
                (f"Boşta bellek, çekirdek ({a.idle_items} kayıt)", b["core_mb"], "≤", BUDGET["core_mb"], "MB"),
                (f"Boşta bellek, WebView dahil ({a.idle_items} kayıt)", b["total_mb"], "≤", BUDGET["total_mb"], "MB"),
                (f"Boşta CPU ({a.idle_items} kayıt)", b["cpu_pct"], "<", BUDGET["cpu_pct"], "%"),
            ]

        # 3. Kaydırma. Ölçüm sırasında pencere arkada kalırsa (kullanıcı başka pencereye geçti)
        # arayüz hatayla biter; en çok üç kez denenir.
        if "scroll" in phases:
            for attempt in range(3):
                app = App(exe, env, "scroll")
                try:
                    s = app.wait("scroll", 60)["data"]
                finally:
                    app.stop()
                if "error" not in s:
                    break
                print(f"kaydırma: {s['error']} (deneme {attempt + 1}/3)", flush=True)
                time.sleep(1)
            else:
                raise RuntimeError("kaydırma ölçülemedi: pencere önde kalmadı")
            s["long_frames_pct"] = round(s["over_33ms"] / max(1, s["frames"]) * 100, 2)
            res["scroll"] = s
            print(f"kaydırma ({a.items} kayıt): {s['fps']} fps, p95 {s['p95_ms']} ms, 33 ms'yi aşan %{s['long_frames_pct']}", flush=True)
            checks += [
                (f"Kaydırma ({a.items} kayıt), kare hızı", s["fps"], "≥", BUDGET["fps"], "fps"),
                ("Kaydırma, 33 ms'yi aşan kare", s["long_frames_pct"], "≤", BUDGET["long_frames_pct"], "%"),
            ]

        ok_all = True
        print()
        for name, v, op, lim, unit in checks:
            ok = {"≤": v <= lim, "<": v < lim, "≥": v >= lim}[op]
            ok_all &= ok
            print(f"  {'✓' if ok else '✗'} {name}: {v} {unit} (bütçe {op} {lim})")
        if a.items in idle and a.items != a.idle_items:
            r = idle[a.items]
            print(f"  · bilgi, {a.items} kayıtta boşta: çekirdek {r['core_mb']} MB, toplam {r['total_mb']} MB, CPU %{r['cpu_pct']}")
        res["passed"] = ok_all
        if a.json:
            a.json.write_text(json.dumps(res, ensure_ascii=False, indent=2) + "\n")
        return 0 if ok_all else 1
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
