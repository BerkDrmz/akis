#!/usr/bin/env python3
"""Akış ile Mister Download Manager'ı (MDM) aynı yerel sunucuda yan yana ölçer.

Sunucu yalnızca 127.0.0.1'de dinler. İki araç her turda art arda koşar, sırası turdan tura değişir;
süre süreç açılışından çıkışa kadardır. İnen her dosyanın SHA-256 özeti denetlenir.

    python3 -I scripts/compare_mdm.py --akis target/release/akis --mdm ".../misterdownloadmanager-cli"
"""
import argparse, hashlib, http.server, json, os, re, shutil, socketserver, statistics, subprocess, tempfile, threading, time
from pathlib import Path

MB = 1_000_000
SCENARIOS = [
    # ad, dosya sayısı, boyut, bağlantı, bağlantı başına bayt/sn, ilk yanıt gecikmesi, ceza eşiği
    ("sinirsiz-8", 1, 200 * MB, 8, 0, 0.0, 0),
    ("sinirsiz-16", 1, 200 * MB, 16, 0, 0.0, 0),
    ("sinirli-8", 1, 100 * MB, 8, 2 * MB, 0.15, 0),
    ("sinirli-16", 1, 100 * MB, 16, 2 * MB, 0.15, 0),
    ("cezali-16", 1, 50 * MB, 16, 2 * MB, 0.05, 8),
    ("kucuk-dosyalar", 10, 2 * MB, 8, 0, 0.05, 0),
]


class State:
    lock = threading.Lock()
    active = 0
    payload = b""
    rate = 0
    delay = 0.0
    limit = 0


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def do_HEAD(self):
        self.serve(False)

    def do_GET(self):
        self.serve(True)

    def serve(self, body):
        s, total = State, len(State.payload)
        time.sleep(s.delay)
        a, b = 0, total
        m = re.match(r"bytes=(\d+)-(\d*)$", self.headers.get("Range", ""))
        if m:
            a, b = int(m[1]), min(int(m[2]) + 1, total) if m[2] else total
            if a >= b:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{total}")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {a}-{b - 1}/{total}")
        else:
            self.send_response(200)
        for k, v in (("Accept-Ranges", "bytes"), ("ETag", '"olcum"'), ("Content-Type", "application/octet-stream"), ("Content-Length", str(b - a))):
            self.send_header(k, v)
        self.end_headers()
        if not body:
            return
        view = memoryview(s.payload)
        with s.lock:
            s.active += 1
        try:
            step = 32 * 1024 if s.rate else 1 << 20
            due = time.monotonic()
            while a < b:
                part = view[a : min(a + step, b)]
                self.wfile.write(part)
                a += len(part)
                if s.rate:
                    # Eşikten çok bağlantı aynı anda veri alıyorsa sunucu hepsini 100 KB/sn'ye düşürür.
                    rate = 100_000 if s.limit and s.active > s.limit else s.rate
                    due = max(due, time.monotonic() - 0.05) + len(part) / rate
                    time.sleep(max(0, due - time.monotonic()))
        except OSError:
            self.close_connection = True
        finally:
            with s.lock:
                s.active -= 1


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    request_queue_size = 256

    def handle_error(self, request, client_address):
        pass  # araçlar işi biten bağlantıyı koparır; beklenen durum


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--akis", type=Path, required=True)
    ap.add_argument("--mdm", type=Path, required=True)
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--only", nargs="*", default=[])
    ap.add_argument("--json", type=Path)
    o = ap.parse_args()
    akis, mdm = o.akis.resolve(), o.mdm.resolve()
    srv = Server(("127.0.0.1", 0), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    tmp = Path(tempfile.mkdtemp(prefix="akis-mdm-"))
    env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp / "ev"), "AKIS_SECRETS": "memory"}
    (tmp / "ev").mkdir()
    noise = os.urandom(200 * MB)
    report = {}
    try:
        for name, count, size, conns, rate, delay, limit in SCENARIOS:
            if o.only and name not in o.only:
                continue
            State.payload, State.rate, State.delay, State.limit = noise[:size], rate, delay, limit
            want = hashlib.sha256(State.payload).hexdigest()
            times = {"akis": [], "mdm": []}
            for run in range(o.runs):
                for tool in ("akis", "mdm") if run % 2 == 0 else ("mdm", "akis"):
                    out = tmp / "inen"
                    out.mkdir()
                    took = 0.0
                    for i in range(count):
                        url = f"http://127.0.0.1:{srv.server_port}/{name}-{i}.bin"
                        # Akış her koşuda boş listeyle başlar: sunucuyu ilk kez görür.
                        cmd = (
                            [akis, "get", url, "-o", out, "-c", str(conns), "--allow-http", "--db", out / "liste.db"]
                            if tool == "akis"
                            else [mdm, "get", url, "-o", out, "-c", str(conns), "--direct"]
                        )
                        t = time.monotonic()
                        r = subprocess.run([str(c) for c in cmd], env=env, capture_output=True, text=True, timeout=180)
                        took += time.monotonic() - t
                        f = out / f"{name}-{i}.bin"
                        if r.returncode or not f.exists() or hashlib.sha256(f.read_bytes()).hexdigest() != want:
                            raise SystemExit(f"{tool} {name}: hata {r.returncode}\n{r.stderr[-800:]}{r.stdout[-400:]}")
                    times[tool].append(round(took, 3))
                    shutil.rmtree(out)
                    time.sleep(0.3)
            report[name] = times
            med = {k: statistics.median(v) for k, v in times.items()}
            print(f"{name:15} akis {med['akis']:7.2f} {sorted(times['akis'])}  mdm {med['mdm']:7.2f} {sorted(times['mdm'])}", flush=True)
    finally:
        srv.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)
    if o.json:
        o.json.write_text(json.dumps(report, indent=1))


if __name__ == "__main__":
    main()
