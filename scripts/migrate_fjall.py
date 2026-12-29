"""Offline SQLite v11 → Fjall migration for Akış on macOS.

Quit Akış and any CLI writers. Build the standalone converter with
    cargo build --release --locked -p akis-core --example transfer_fjall
Run this script with paths to that binary, the original akis.db, and a new
akis.fjall directory next to it. It leaves the original database in place
and creates a separate verified backup. The desktop app never runs Python.
"""

import contextlib
import ctypes
import fcntl
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

TABLES = {
    "downloads": "id url dir name status size downloaded connections expected_sha256 sha256 path error created_at updated_at finished_at settings needs_link queue_id queue_pos category note deleting_at delete_file checks pending_name replaces started_at active_ms error_code",
    "settings": "key value updated_at",
    "events": "id download_id at kind detail",
    "hosts": "host max_connections ttfb_ms protocol ranges backoff_until backoff_level updated_at proven_connections cdn best_connections",
    "queues": "id name kind max_active running created_at schedule",
}


def require(b, msg):
    if not b:
        raise RuntimeError(msg)


def dump(value):
    return json.dumps(
        value,
        ensure_ascii=False,
        allow_nan=False,
        sort_keys=True,
        separators=(",", ":"),
    ).encode("utf-8")


@contextlib.contextmanager
def read(db):
    db = Path(db)
    require(db.is_file() and not db.is_symlink(), "expected a regular source file")
    with contextlib.closing(
        sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True, timeout=8)
    ) as c:
        c.row_factory = sqlite3.Row
        c.execute("PRAGMA query_only=ON")
        c.execute("PRAGMA trusted_schema=OFF")
        c.execute("BEGIN")
        require(c.execute("PRAGMA user_version").fetchone()[0] == 11, "unknown schema")
        require(
            c.execute("PRAGMA integrity_check").fetchone()[0] == "ok",
            "source integrity check failed",
        )
        require(
            not c.execute("PRAGMA foreign_key_check").fetchall(),
            "foreign key check failed",
        )
        names = {
            r[0]
            for r in c.execute(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"
            )
        }
        require(names == set(TABLES), "unexpected table")
        for table, cols in TABLES.items():
            require(
                {r[1] for r in c.execute("pragma table_info(" + table + ")")}
                == set(cols.split()),
                "unexpected columns in " + table,
            )
        yield c


def raw(c):
    return {
        t: [
            dict(r)
            for r in c.execute(
                "SELECT rowid AS internal_rowid,* FROM " + t + " ORDER BY rowid"
            )
        ]
        for t in TABLES
    }


def sync(path):
    with Path(path).open("rb") as f:
        os.fsync(f.fileno())
        if sys.platform == "darwin":
            fcntl.fcntl(f.fileno(), getattr(fcntl, "F_FULLFSYNC", 51))


def syncdir(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def backup(db, copy):
    copy = Path(copy)
    require(not copy.exists(), "backup destination exists")
    fd = os.open(copy, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    os.close(fd)
    with read(db) as source, contextlib.closing(sqlite3.connect(copy)) as target:
        source_rows = raw(source)
        source.backup(target)
        target.commit()
        require(
            target.execute("pragma journal_mode=delete").fetchone()[0] == "delete",
            "snapshot not standalone",
        )
    sync(copy)
    syncdir(copy.parent)
    with read(copy) as closed:
        require(raw(closed) == source_rows, "backup verification failed")
    return {t: len(rs) for t, rs in source_rows.items()}


def compare(db, copy):
    with read(db) as a, read(copy) as b:
        require(raw(a) == raw(b), "source changed since snapshot")


def inactive(path):
    with read(path) as c:
        statuses = dict(
            c.execute("SELECT status, count(*) FROM downloads GROUP BY status")
        )
        require(
            set(statuses) <= {"done", "paused", "failed"}, "active or queued download"
        )
        require(
            not c.execute(
                "SELECT 1 FROM downloads WHERE deleting_at IS NOT NULL LIMIT 1"
            ).fetchone(),
            "deletion pending",
        )
        require(
            not c.execute("SELECT 1 FROM queues WHERE running=1 LIMIT 1").fetchone(),
            "active queue",
        )
        for row in c.execute("SELECT value FROM settings WHERE key='torrents'"):
            for t in json.loads(row[0]):
                require(
                    t["state"].lower() in ("paused", "done", "error"), "active torrent"
                )
        print("Source status", statuses, flush=True)


def payload(path):
    with read(path) as c:
        jobs = []
        for row in c.execute("SELECT * FROM downloads ORDER BY id"):
            r = dict(row)
            deleting = r.pop("deleting_at")
            delete_file = r.pop("delete_file")
            r["settings"] = (
                json.loads(r["settings"]) if r["settings"] is not None else {}
            )
            r["checks"] = json.loads(r["checks"]) if r["checks"] is not None else []
            r["needs_link"] = bool(r["needs_link"])
            r["missing"] = False
            jobs.append(
                {
                    "record": r,
                    "deleted": None
                    if deleting is None
                    else [deleting, bool(delete_file)],
                }
            )
        qs = []
        for row in c.execute("SELECT * FROM queues ORDER BY id"):
            q = dict(row)
            q.pop("created_at")
            q["running"] = bool(q["running"])
            q["schedule"] = (
                json.loads(q["schedule"]) if q["schedule"] is not None else {}
            )
            qs.append(q)
        events = [
            (r[0], {"at": r[1], "kind": r[2], "detail": r[3]})
            for r in c.execute(
                "SELECT download_id,at,kind,detail FROM events ORDER BY download_id,at,id"
            )
        ]
        hosts = [dict(row) for row in c.execute("SELECT * FROM hosts ORDER BY host")]
        for h in hosts:
            if h["ranges"] is not None:
                h["ranges"] = bool(h["ranges"])
        settings = dict(c.execute("SELECT key,value FROM settings ORDER BY key"))
        for v in settings.values():
            json.loads(v)
        return dump(
            {
                "version": 11,
                "jobs": jobs,
                "queues": qs,
                "hosts": hosts,
                "events": events,
                "settings": settings,
            }
        )


def transfer(tool, source, dest, operation="import", live=False):
    env = os.environ.copy()
    env.pop("AKIS_FJALL_CLIENT", None)
    if live:
        env["AKIS_FJALL_CLIENT"] = "1"
    if operation == "import":
        require(not Path(dest).exists(), "destination already exists")
    p = subprocess.run(
        [tool, operation, dest],
        input=payload(source),
        capture_output=True,
        env=env,
        timeout=45,
        check=False,
    )
    if p.returncode:
        raise RuntimeError(
            "migration check failed: " + p.stderr.decode(errors="replace")[:180]
        )
    print(p.stdout.decode().strip(), flush=True)


def main():
    os.umask(0o077)
    if sys.platform != "darwin" or len(sys.argv) != 4:
        raise SystemExit("macOS: migrate_fjall.py TRANSFER_TOOL akis.db akis.fjall")
    tool = Path(sys.argv[1]).resolve(strict=True)
    original = Path(sys.argv[2]).absolute()
    dest = Path(sys.argv[3]).absolute()
    require(original.is_file() and not original.is_symlink(), "invalid source")
    require(
        dest.parent.samefile(original.parent) and dest.name == "akis.fjall",
        "unexpected destination",
    )
    require(not dest.exists() and not dest.is_symlink(), "destination exists")
    lock = original.with_name(original.name + ".lock")
    with os.fdopen(
        os.open(lock, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600), "r+b"
    ) as f:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        inactive(original)
        private = Path(tempfile.mkdtemp(prefix="akis-backup-", dir=original.parent))
        snapshot = private / "akis-v11.sqlite"
        pending = private / "staged.fjall"
        backup(original, snapshot)
        syncdir(original.parent)
        transfer(tool, snapshot, pending)
        transfer(tool, snapshot, pending, "verify")
        compare(original, snapshot)
        # RENAME_EXCL prevents replacing an existing profile even in a race.
        lib = ctypes.CDLL(None, use_errno=True)
        if lib.renamex_np(os.fsencode(pending), os.fsencode(dest), 4):
            errno = ctypes.get_errno()
            raise OSError(errno, os.strerror(errno))
        syncdir(dest.parent)
        syncdir(private)
        print("Verified backup", snapshot)


if __name__ == "__main__":
    main()
