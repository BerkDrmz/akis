#!/usr/bin/env python3
"""Akış açık benchmark paketi (§13 #36).

Yerel, tekrarlanabilir HTTP/1.1 Range laboratuvar sunucusu üzerinde Akış (`akis get`),
`curl`, ve kuruluysa `aria2c` / `wget` karşılaştırması yapar.

Ölçülenler:
- Süre (ms) ve aktarım hızı (MiB/s) — çalıştırmaların ortancası, min ve maks değerleri
- Sunucunun fiilen gönderdiği bayt ve fazla indirme (overhead %) — Akış bütçesi <= %1,0
- SHA-256 bütünlük doğrulaması (her çalıştırmada)
- İsteğe bağlı taban dosya (`--baseline`) ile CI gerileme alarmı (exit code 1)

Kullanım:
    python3 -I scripts/benchmark.py --size-mb 16 --runs 3 --connections 8 --json bench.json
"""

from __future__ import annotations

import argparse
import hashlib
import http.server
import json
import os
import platform
import shutil
import socketserver
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class StatsTracker:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self.bytes_sent = 0
        self.requests = 0

    def reset(self) -> None:
        with self._lock:
            self.bytes_sent = 0
            self.requests = 0

    def add(self, n: int) -> None:
        with self._lock:
            self.bytes_sent += n

    def inc_req(self) -> None:
        with self._lock:
            self.requests += 1


def make_handler(payload: bytes, etag: str, tracker: StatsTracker, per_conn_bps: float, rtt_s: float):
    total = len(payload)

    class RangeHandler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args) -> None:  # noqa: A002
            return

        def _write_throttled(self, view: memoryview) -> None:
            chunk = 64 * 1024
            pos = 0
            start = time.monotonic()
            n = len(view)
            while pos < n:
                end = min(pos + chunk, n)
                part = view[pos:end]
                try:
                    self.wfile.write(part)
                    self.wfile.flush()
                except (BrokenPipeError, ConnectionResetError):
                    return
                sent = end - pos
                tracker.add(sent)
                pos = end
                if per_conn_bps > 0:
                    expected = pos / per_conn_bps
                    delay = expected - (time.monotonic() - start)
                    if delay > 0:
                        time.sleep(delay)

        def do_HEAD(self) -> None:  # noqa: N802
            tracker.inc_req()
            if rtt_s > 0:
                time.sleep(rtt_s)
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(total))
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("ETag", etag)
            self.send_header("Connection", "close")
            self.end_headers()

        def do_GET(self) -> None:  # noqa: N802
            tracker.inc_req()
            if rtt_s > 0:
                time.sleep(rtt_s)
            rng = self.headers.get("Range")
            if rng and rng.startswith("bytes="):
                spec = rng[6:].split(",")[0].strip()
                s_raw, _, e_raw = spec.partition("-")
                if s_raw == "":
                    suffix = int(e_raw)
                    start = max(0, total - suffix)
                    end = total - 1
                else:
                    start = int(s_raw)
                    end = total - 1 if e_raw == "" else min(int(e_raw), total - 1)
                if start >= total or end < start:
                    self.send_response(416)
                    self.send_header("Content-Range", f"bytes */{total}")
                    self.send_header("Content-Length", "0")
                    self.send_header("Connection", "close")
                    self.end_headers()
                    return
                length = end - start + 1
                self.send_response(206)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Accept-Ranges", "bytes")
                self.send_header("ETag", etag)
                self.send_header("Content-Range", f"bytes {start}-{end}/{total}")
                self.send_header("Content-Length", str(length))
                self.send_header("Connection", "close")
                self.end_headers()
                self._write_throttled(memoryview(payload)[start : end + 1])
                return

            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("ETag", etag)
            self.send_header("Content-Length", str(total))
            self.send_header("Connection", "close")
            self.end_headers()
            self._write_throttled(memoryview(payload))

    return RangeHandler


class ThreadedServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            b = f.read(1 << 20)
            if not b:
                break
            h.update(b)
    return h.hexdigest()


def find_akis(explicit: Path | None) -> Path | None:
    if explicit:
        return explicit if explicit.is_file() else None
    for cand in (
        ROOT / "target/release/akis",
        ROOT / "target/debug/akis",
        ROOT / "target/release/akis.exe",
        ROOT / "target/debug/akis.exe",
    ):
        if cand.is_file():
            return cand
    found = shutil.which("akis")
    return Path(found) if found else None


def run_tool(name: str, cmd: list[str], out_file: Path, expected_sha: str, file_size: int, tracker: StatsTracker) -> dict:
    tracker.reset()
    t0 = time.perf_counter()
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    elapsed = max(time.perf_counter() - t0, 1e-6)
    bytes_sent = tracker.bytes_sent
    requests = tracker.requests
    ok = proc.returncode == 0 and out_file.is_file()
    actual_sha = sha256_file(out_file) if ok else ""
    sha_ok = ok and actual_sha == expected_sha
    overhead_pct = ((bytes_sent - file_size) / file_size) * 100.0 if file_size > 0 else 0.0
    mib_s = (file_size / (1024 * 1024)) / elapsed
    return {
        "tool": name,
        "returncode": proc.returncode,
        "elapsed_ms": round(elapsed * 1000.0, 2),
        "throughput_mib_s": round(mib_s, 2),
        "bytes_sent": bytes_sent,
        "requests": requests,
        "overhead_pct": round(overhead_pct, 3),
        "sha256_ok": sha_ok,
        "stderr": "" if sha_ok else (proc.stderr[-400:] if proc.stderr else ""),
    }


def summarize_runs(runs: list[dict]) -> dict:
    times = [r["elapsed_ms"] for r in runs]
    speeds = [r["throughput_mib_s"] for r in runs]
    overheads = [r["overhead_pct"] for r in runs]
    return {
        "runs": len(runs),
        "all_sha256_ok": all(r["sha256_ok"] for r in runs),
        "median_ms": round(statistics.median(times), 2),
        "min_ms": round(min(times), 2),
        "max_ms": round(max(times), 2),
        "median_mib_s": round(statistics.median(speeds), 2),
        "max_overhead_pct": round(max(overheads), 3),
        "median_overhead_pct": round(statistics.median(overheads), 3),
        "raw": runs,
    }


def format_markdown(report: dict) -> str:
    cfg = report["config"]
    lines = [
        f"### Akış Açık Benchmark Raporu ({cfg['size_mb']} MiB × {cfg['runs']} tur, {cfg['connections']} bağlantı)",
        "",
        "| Araç | Ortanca Süre (ms) | Ortanca Hız (MiB/s) | Maks Fazla İndirme (%) | SHA-256 |",
        "|---|---:|---:|---:|:---:|",
    ]
    for tool, s in report["results"].items():
        sha = "OK" if s["all_sha256_ok"] else "FAIL"
        lines.append(
            f"| `{tool}` | {s['median_ms']:.1f} | {s['median_mib_s']:.2f} | {s['max_overhead_pct']:.3f}% | {sha} |"
        )
    if report["alerts"]:
        lines.append("")
        lines.append("**Gerileme / Bütçe Alarmları:**")
        for a in report["alerts"]:
            lines.append(f"- {a}")
    return "\n".join(lines) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description="Akış açık benchmark paketi (§13 #36)")
    ap.add_argument("--size-mb", type=int, default=16, help="Test dosyası boyutu (MiB)")
    ap.add_argument("--runs", type=int, default=3, help="Araç başına yineleme sayısı")
    ap.add_argument("--connections", type=int, default=8, help="Çok bağlantılı araçlar için bağlantı sayısı")
    ap.add_argument("--per-conn-mbps", type=float, default=0.0, help="Bağlantı başına hız sınırı (MiB/s, 0=sınırsız)")
    ap.add_argument("--rtt-ms", type=float, default=0.0, help="İstek başına yapay gecikme (ms)")
    ap.add_argument("--akis-bin", type=Path, default=None, help="akis ikili yolu")
    ap.add_argument("--max-overhead-pct", type=float, default=1.0, help="Akış için izin verilen maks fazla indirme (%%)")
    ap.add_argument("--baseline", type=Path, default=None, help="Önceki benchmark JSON dosyası (CI gerileme denetimi)")
    ap.add_argument("--max-regression-pct", type=float, default=20.0, help="Tabana göre izin verilen maks hız düşüşü (%%)")
    ap.add_argument("--json", type=str, default=None, help="Ham veriyi yazılacak JSON dosyası (veya '-' stdout)")
    ap.add_argument("--markdown", type=Path, default=None, help="Markdown özet dosyası")
    args = ap.parse_args()

    file_size = args.size_mb * 1024 * 1024
    # Deterministik sahte rastgele veri (sıkıştırılamaz, tekrarlanabilir).
    rng_seed = hashlib.sha256(f"akis-bench-{args.size_mb}".encode()).digest()
    blocks = []
    cur = rng_seed
    needed = (file_size + 31) // 32
    # Hızlı üretim: 1 MiB blok üretip XOR ile çoğalt.
    chunk_1m = bytearray()
    while len(chunk_1m) < 1024 * 1024:
        cur = hashlib.sha256(cur).digest()
        chunk_1m.extend(cur)
    payload_buf = bytearray()
    for i in range(args.size_mb):
        xor_b = (i * 37 + 13) & 0xFF
        payload_buf.extend(bytes(b ^ xor_b for b in chunk_1m))
    payload = bytes(payload_buf[:file_size])
    expected_sha = hashlib.sha256(payload).hexdigest()
    etag = f'"{expected_sha[:16]}"'

    tracker = StatsTracker()
    per_conn_bps = args.per_conn_mbps * 1024 * 1024 if args.per_conn_mbps > 0 else 0.0
    handler = make_handler(payload, etag, tracker, per_conn_bps, args.rtt_ms / 1000.0)
    server = ThreadedServer(("127.0.0.1", 0), handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    url = f"http://127.0.0.1:{port}/benchmark.bin"

    akis_bin = find_akis(args.akis_bin)
    curl_bin = shutil.which("curl")
    aria2_bin = shutil.which("aria2c")
    wget_bin = shutil.which("wget")

    tmp = Path(tempfile.mkdtemp(prefix="akis-bench-"))
    results: dict[str, dict] = {}
    try:
        tools: list[tuple[str, object]] = []
        if akis_bin:
            def make_akis(run_dir: Path, idx: int):
                out = run_dir / f"akis-{idx}.bin"
                db = run_dir / f"akis-{idx}.db"
                cmd = [
                    str(akis_bin), "get", url,
                    "-o", str(run_dir),
                    "--name", out.name,
                    "-c", str(args.connections),
                    "--allow-http",
                    "--db", str(db),
                ]
                return cmd, out
            tools.append(("akis", make_akis))
        if curl_bin:
            def make_curl(run_dir: Path, idx: int):
                out = run_dir / f"curl-{idx}.bin"
                return [curl_bin, "-sS", "-f", "-L", "-o", str(out), url], out
            tools.append(("curl", make_curl))
        if aria2_bin:
            def make_aria2(run_dir: Path, idx: int):
                out = run_dir / f"aria2-{idx}.bin"
                cmd = [
                    aria2_bin, "--quiet=true", "--allow-overwrite=true",
                    "-x", str(args.connections), "-s", str(args.connections),
                    "-d", str(run_dir), "-o", out.name, url,
                ]
                return cmd, out
            tools.append(("aria2c", make_aria2))
        if wget_bin:
            def make_wget(run_dir: Path, idx: int):
                out = run_dir / f"wget-{idx}.bin"
                return [wget_bin, "-q", "-O", str(out), url], out
            tools.append(("wget", make_wget))

        if not tools:
            sys.stderr.write("Hiçbir benchmark aracı bulunamadı (akis/curl/aria2c/wget).\n")
            return 2

        for name, factory in tools:
            runs = []
            for i in range(args.runs):
                rdir = tmp / f"{name}-{i}"
                rdir.mkdir(parents=True, exist_ok=True)
                cmd, out = factory(rdir, i)
                runs.append(run_tool(name, cmd, out, expected_sha, file_size, tracker))
            results[name] = summarize_runs(runs)
    finally:
        server.shutdown()
        server.server_close()
        shutil.rmtree(tmp, ignore_errors=True)

    alerts: list[str] = []
    if "akis" in results:
        ak = results["akis"]
        if not ak["all_sha256_ok"]:
            alerts.append("Akış SHA-256 bütünlük doğrulaması başarısız oldu!")
        if ak["max_overhead_pct"] > args.max_overhead_pct:
            alerts.append(
                f"Akış fazla indirme oranı bütçeyi aştı: {ak['max_overhead_pct']:.3f}% > {args.max_overhead_pct:.3f}%"
            )
        if args.baseline and args.baseline.is_file():
            base = json.loads(args.baseline.read_text(encoding="utf-8"))
            base_speed = base.get("results", {}).get("akis", {}).get("median_mib_s", 0.0)
            if base_speed > 0:
                drop_pct = ((base_speed - ak["median_mib_s"]) / base_speed) * 100.0
                if drop_pct > args.max_regression_pct:
                    alerts.append(
                        f"Akış hızında gerileme: {ak['median_mib_s']:.2f} MiB/s vs taban {base_speed:.2f} MiB/s (-{drop_pct:.1f}%)"
                    )

    report = {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "python": platform.python_version(),
        "expected_sha256": expected_sha,
        "config": {
            "size_mb": args.size_mb,
            "runs": args.runs,
            "connections": args.connections,
            "per_conn_mbps": args.per_conn_mbps,
            "rtt_ms": args.rtt_ms,
            "max_overhead_pct": args.max_overhead_pct,
        },
        "results": results,
        "alerts": alerts,
        "passed": len(alerts) == 0,
    }

    md = format_markdown(report)
    if args.markdown:
        args.markdown.write_text(md, encoding="utf-8")
    if args.json == "-":
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(md, end="")
        if args.json:
            Path(args.json).write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
