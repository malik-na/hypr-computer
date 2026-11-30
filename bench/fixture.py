#!/usr/bin/env python3
"""The bench's web server and checks, run on the target. Standard library only.

    fixture.py serve DIR PORT        serve DIR/www on 127.0.0.1:PORT; a page's POST /record (a JSON object)
                                     is added to DIR/out/records.jsonl. Writes DIR/fixture.ready once listening.
    fixture.py check DIR WANT        exit 0 iff WANT is met (see met)
    fixture.py solve DIR PORT WANT   do what a correct agent leaves behind: post WANT's records, write its file

WANT is JSON: {"records": [...]}, each one a record some page must have posted (every key and value in it),
and/or {"file": [path under DIR, text]}, a file whose text, stripped, must be exactly that.
"""
from __future__ import annotations

import json
import sys
import threading
import urllib.request
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


def records(run_dir: Path) -> list[dict]:
    path = run_dir / "out" / "records.jsonl"
    lines = path.read_text().splitlines() if path.exists() else []
    return [json.loads(line) for line in lines if line.strip()]


def met(run_dir: Path, want: dict) -> bool:
    seen = records(run_dir)
    for wanted in want.get("records", []):
        if not any(all(k in r and r[k] == v for k, v in wanted.items()) for r in seen):
            return False
    if "file" in want:
        path, text = want["file"]
        f = run_dir / path
        if not f.is_file() or f.read_text().strip() != text:
            return False
    return True


def serve(run_dir: Path, port: int) -> None:
    out = run_dir / "out"
    out.mkdir(parents=True, exist_ok=True)
    lock = threading.Lock()

    class Handler(SimpleHTTPRequestHandler):
        def end_headers(self):
            self.send_header("Cache-Control", "no-store")
            super().end_headers()

        def do_POST(self):
            try:
                record = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))))
            except ValueError:
                record = None
            if self.path != "/record" or not isinstance(record, dict):
                self.send_error(400)
                return
            with lock, (out / "records.jsonl").open("a") as f:
                f.write(json.dumps(record) + "\n")
            self.send_response(204)
            self.end_headers()

        def log_message(self, *_):
            pass

    ThreadingHTTPServer.allow_reuse_address = True
    server = ThreadingHTTPServer(("127.0.0.1", port), partial(Handler, directory=str(run_dir / "www")))
    (run_dir / "fixture.ready").write_text(str(port))
    server.serve_forever()


def solve(run_dir: Path, port: int, want: dict) -> None:
    for record in want.get("records", []):
        req = urllib.request.Request(f"http://127.0.0.1:{port}/record", json.dumps(record).encode(),
                                     {"Content-Type": "application/json"})
        urllib.request.urlopen(req, timeout=5).close()
    if "file" in want:
        path, text = want["file"]
        (run_dir / path).parent.mkdir(parents=True, exist_ok=True)
        (run_dir / path).write_text(text + "\n")


def main(argv: list[str]) -> int:
    command, args = (argv[0], argv[1:]) if argv else ("", [])
    if command == "serve" and len(args) == 2:
        serve(Path(args[0]), int(args[1]))
    elif command == "check" and len(args) == 2:
        return 0 if met(Path(args[0]), json.loads(args[1])) else 1
    elif command == "solve" and len(args) == 3:
        solve(Path(args[0]), int(args[1]), json.loads(args[2]))
    else:
        print(__doc__, file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
