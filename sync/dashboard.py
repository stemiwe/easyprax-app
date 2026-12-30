#!/usr/bin/env python3
"""easyPrax Clients & Video Management Dashboard backend (stdlib Python 3).

Modes:
  sync/dashboard.py --refresh              Pull live practices & codes from `meet` via SSH and write
                                           git-ignored `sync/dashboard-data.js` for `dashboard.html`.
  sync/dashboard.py --serve [--port 8788]  Run a localhost-only live management server for `dashboard.html`
                                           (1-click video toggle, labels, customer notes, access codes,
                                           suspend/resume) and open it in the browser.

Privacy:
  Live server data (`sync/dashboard-data.js`) and optional local customer notes (`sync/clients.json`)
  are git-ignored so real customer names/emails never enter the repository.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.parse
import uuid
import webbrowser

SYNC_DIR = Path(__file__).resolve().parent
PROJ_DIR = SYNC_DIR.parent
DASH_HTML = PROJ_DIR / "dashboard.html"
DATA_JS = SYNC_DIR / "dashboard-data.js"
CLIENTS_JSON = SYNC_DIR / "clients.json"
SSH_HOST = os.environ.get("EASYPRAX_MEET_HOST", "meet")

CODE_USED_RE = re.compile(
    r"^([0-9a-f]{8})\s+created\s+(.+? UTC)\s+(?:video=(on|off)\s+)?used\s+(.+? UTC)\s+practice\s+([0-9a-f-]+)$"
)
CODE_UNUSED_RE = re.compile(
    r"^([0-9a-f]{8})\s+created\s+(.+? UTC)\s+(?:video=(on|off)\s+)?unused$"
)


def now_iso() -> str:
    return datetime.now().strftime("%Y-%m-%d %H:%M")


def ssh_sync(*args: str, timeout: int = 20) -> str:
    cmd = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", SSH_HOST, *args]
    try:
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError(f"SSH to {SSH_HOST} timed out") from exc
    except OSError as exc:
        raise RuntimeError(f"SSH failed: {exc}") from exc
    if res.returncode != 0:
        detail = res.stderr.strip() or res.stdout.strip() or f"exit {res.returncode}"
        raise RuntimeError(f"ssh {SSH_HOST}: {detail}")
    return res.stdout


def load_clients_meta() -> dict[str, dict[str, str]]:
    if not CLIENTS_JSON.is_file():
        return {}
    try:
        raw = json.loads(CLIENTS_JSON.read_text(encoding="utf-8"))
        return raw if isinstance(raw, dict) else {}
    except (OSError, ValueError):
        return {}


def save_clients_meta(meta: dict[str, dict[str, str]]) -> None:
    tmp = CLIENTS_JSON.with_suffix(".json.tmp")
    tmp.write_text(json.dumps(meta, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.chmod(tmp, 0o600)
    tmp.replace(CLIENTS_JSON)


def fetch_practices() -> list[dict]:
    out = ssh_sync("/opt/easyprax-sync/server/list-practices")
    meta = load_clients_meta()
    rows = []
    for idx, line in enumerate(out.splitlines(), start=1):
        if not line.strip():
            continue
        parts = line.split("\t")
        if len(parts) < 6:
            continue
        pid = parts[0].strip()
        created_ts = int(parts[1]) if parts[1].isdigit() else 0
        created_date = (
            datetime.fromtimestamp(created_ts, tz=timezone.utc).strftime("%Y-%m-%d") if created_ts else ""
        )
        status_raw = parts[5].strip()
        suspended = status_raw.startswith("suspended")
        video_raw = parts[6].strip() if len(parts) > 6 else "video:on"
        key_raw = parts[7].strip() if len(parts) > 7 else "key:no"
        label = parts[8].strip() if len(parts) > 8 else ""
        extra = meta.get(pid) if isinstance(meta.get(pid), dict) else {}
        rows.append(
            {
                "index": idx,
                "id": pid,
                "created_at": created_ts,
                "created": created_date,
                "devices": int(parts[2]) if parts[2].isdigit() else 0,
                "used_bytes": int(parts[3]) if parts[3].isdigit() else 0,
                "head_seq": int(parts[4]) if parts[4].isdigit() else 0,
                "suspended": suspended,
                "status": "suspended" if suspended else "active",
                "video_enabled": video_raw != "video:off",
                "has_meet_key": key_raw == "key:yes",
                "label": label,
                "email": str(extra.get("email") or ""),
                "plan": str(extra.get("plan") or ""),
                "notes": str(extra.get("notes") or ""),
            }
        )
    return rows


def fetch_codes() -> list[dict]:
    out = ssh_sync("/opt/easyprax-sync/server/list-codes")
    codes = []
    for line in out.splitlines():
        line = line.strip()
        if not line or line.endswith("unused") and " codes, " in line:
            continue
        m = CODE_USED_RE.match(line)
        if m:
            codes.append(
                {
                    "id": m.group(1),
                    "created": m.group(2),
                    "video_enabled": (m.group(3) or "off") == "on",
                    "used_at": m.group(4),
                    "practice_id": m.group(5),
                }
            )
            continue
        m = CODE_UNUSED_RE.match(line)
        if m:
            codes.append(
                {
                    "id": m.group(1),
                    "created": m.group(2),
                    "video_enabled": (m.group(3) or "off") == "on",
                    "used_at": None,
                    "practice_id": None,
                }
            )
    return codes


def write_snapshot(payload: dict) -> None:
    content = "// Auto-generated by sync/dashboard.py (git-ignored)\nwindow.EASYPRAX_DASHBOARD = "
    content += json.dumps(payload, ensure_ascii=False, indent=2) + ";\n"
    tmp = DATA_JS.with_suffix(".js.tmp")
    tmp.write_text(content, encoding="utf-8")
    os.chmod(tmp, 0o600)
    tmp.replace(DATA_JS)


def refresh_snapshot() -> dict:
    practices = fetch_practices()
    codes = fetch_codes()
    payload = {
        "updated_at": now_iso(),
        "host": SSH_HOST,
        "practices": practices,
        "codes": codes,
    }
    write_snapshot(payload)
    return payload


def load_cached_snapshot() -> dict:
    if DATA_JS.is_file():
        text = DATA_JS.read_text(encoding="utf-8")
        marker = "window.EASYPRAX_DASHBOARD = "
        pos = text.find(marker)
        if pos != -1:
            raw = text[pos + len(marker) :].strip().rstrip(";")
            try:
                data = json.loads(raw)
                if isinstance(data, dict):
                    return data
            except ValueError:
                pass
    return {"updated_at": "", "host": SSH_HOST, "practices": [], "codes": []}


def validate_uuid(raw: str) -> str:
    try:
        return str(uuid.UUID(str(raw).strip()))
    except ValueError as exc:
        raise ValueError(f"invalid practice_id: {raw}") from exc


class DashboardHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt: str, *args) -> None:
        # Stay quiet unless debugging.
        pass

    def _send_json(self, code: int, obj: dict) -> None:
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _send_file(self, path: Path, mime: str) -> None:
        if not path.is_file():
            self.send_error(HTTPStatus.NOT_FOUND)
            return
        body = path.read_bytes()
        self.send_response(HTTPStatus.OK)
        self.send_header("Content-Type", mime)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _check_local_origin(self) -> bool:
        host = self.headers.get("Host", "")
        if not (host.startswith("127.0.0.1:") or host.startswith("localhost:")):
            return False
        origin = self.headers.get("Origin", "")
        if origin and not (origin.startswith("http://127.0.0.1:") or origin.startswith("http://localhost:")):
            return False
        return True

    def _read_json(self) -> dict:
        length = int(self.headers.get("Content-Length") or "0")
        if length > 65536:
            raise ValueError("body too large")
        raw = self.rfile.read(length) if length else b"{}"
        data = json.loads(raw.decode("utf-8"))
        if not isinstance(data, dict):
            raise ValueError("expected JSON object")
        return data

    def do_GET(self) -> None:
        parsed = urllib.parse.urlparse(self.path)
        if parsed.path in ("/", "/dashboard.html"):
            self._send_file(DASH_HTML, "text/html; charset=utf-8")
            return
        if parsed.path == "/sync/dashboard-data.js":
            if DATA_JS.is_file():
                self._send_file(DATA_JS, "text/javascript; charset=utf-8")
            else:
                self.send_response(HTTPStatus.OK)
                self.send_header("Content-Type", "text/javascript; charset=utf-8")
                self.end_headers()
                self.wfile.write(b"window.EASYPRAX_DASHBOARD = null;\n")
            return
        if parsed.path == "/api/status":
            self._send_json(HTTPStatus.OK, {"live": True, "host": SSH_HOST})
            return
        if parsed.path == "/api/data":
            qs = urllib.parse.parse_qs(parsed.query)
            if qs.get("cached") == ["1"]:
                self._send_json(HTTPStatus.OK, {"ok": True, "live": True, "data": load_cached_snapshot()})
                return
            try:
                data = refresh_snapshot()
                self._send_json(HTTPStatus.OK, {"ok": True, "live": True, "data": data})
            except Exception as exc:
                self._send_json(
                    HTTPStatus.OK,
                    {"ok": False, "live": True, "error": str(exc), "data": load_cached_snapshot()},
                )
            return
        self.send_error(HTTPStatus.NOT_FOUND)

    def do_POST(self) -> None:
        if not self._check_local_origin():
            self._send_json(HTTPStatus.FORBIDDEN, {"ok": False, "error": "forbidden origin"})
            return
        parsed = urllib.parse.urlparse(self.path)
        try:
            body = self._read_json()
            if parsed.path == "/api/video":
                pid = validate_uuid(body.get("practice_id", ""))
                enabled = bool(body.get("enabled"))
                cmd = "/opt/easyprax-sync/server/enable-video" if enabled else "/opt/easyprax-sync/server/disable-video"
                out = ssh_sync(cmd, pid).strip()
                data = refresh_snapshot()
                self._send_json(HTTPStatus.OK, {"ok": True, "message": out, "data": data})
                return
            if parsed.path == "/api/label":
                pid = validate_uuid(body.get("practice_id", ""))
                label = str(body.get("label") or "").replace("\t", " ").replace("\n", " ").strip()[:200]
                out = ssh_sync("/opt/easyprax-sync/server/label-practice", pid, label).strip()
                data = refresh_snapshot()
                self._send_json(HTTPStatus.OK, {"ok": True, "message": out, "data": data})
                return
            if parsed.path == "/api/client-meta":
                pid = validate_uuid(body.get("practice_id", ""))
                meta = load_clients_meta()
                meta[pid] = {
                    "email": str(body.get("email") or "").strip()[:200],
                    "plan": str(body.get("plan") or "").strip()[:60],
                    "notes": str(body.get("notes") or "").strip()[:1000],
                }
                save_clients_meta(meta)
                if "label" in body:
                    label = str(body.get("label") or "").replace("\t", " ").replace("\n", " ").strip()[:200]
                    ssh_sync("/opt/easyprax-sync/server/label-practice", pid, label)
                data = refresh_snapshot()
                self._send_json(HTTPStatus.OK, {"ok": True, "message": "saved", "data": data})
                return
            if parsed.path == "/api/new-code":
                count = int(body.get("count") or 1)
                if not 1 <= count <= 50:
                    raise ValueError("count must be 1..50")
                video = bool(body.get("video"))
                args = ["/opt/easyprax-sync/server/new-code", "--count", str(count)]
                if video:
                    args.append("--video")
                out = ssh_sync(*args)
                codes = [ln.strip() for ln in out.splitlines() if ln.strip()]
                data = refresh_snapshot()
                self._send_json(HTTPStatus.OK, {"ok": True, "codes": codes, "data": data})
                return
            if parsed.path == "/api/suspend":
                pid = validate_uuid(body.get("practice_id", ""))
                out = ssh_sync("/opt/easyprax-sync/server/suspend-practice", pid).strip()
                data = refresh_snapshot()
                self._send_json(HTTPStatus.OK, {"ok": True, "message": out, "data": data})
                return
            if parsed.path == "/api/resume":
                pid = validate_uuid(body.get("practice_id", ""))
                out = ssh_sync("/opt/easyprax-sync/server/resume-practice", pid).strip()
                data = refresh_snapshot()
                self._send_json(HTTPStatus.OK, {"ok": True, "message": out, "data": data})
                return
            self._send_json(HTTPStatus.NOT_FOUND, {"ok": False, "error": "unknown endpoint"})
        except ValueError as exc:
            self._send_json(HTTPStatus.BAD_REQUEST, {"ok": False, "error": str(exc)})
        except Exception as exc:
            self._send_json(HTTPStatus.BAD_GATEWAY, {"ok": False, "error": str(exc)})


def main() -> None:
    ap = argparse.ArgumentParser(description="easyPrax Clients & Video Management Dashboard")
    ap.add_argument("--refresh", action="store_true", help="Pull live data from meet and update sync/dashboard-data.js")
    ap.add_argument("--serve", action="store_true", help="Start localhost web server for live 1-click management")
    ap.add_argument("--port", type=int, default=8788, help="Port for --serve (default 8788)")
    ap.add_argument("--no-browser", action="store_true", help="Do not open browser automatically with --serve")
    args = ap.parse_args()

    if args.serve:
        server = ThreadingHTTPServer(("127.0.0.1", args.port), DashboardHandler)
        url = f"http://127.0.0.1:{args.port}/"
        print(f"easyPrax Dashboard live manager listening on {url} (SSH host: {SSH_HOST})")
        print("Press Ctrl+C to stop.")
        if not args.no_browser:
            webbrowser.open(url)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            print("\nstopped.")
        return

    # Default or --refresh
    try:
        data = refresh_snapshot()
    except Exception as exc:
        print(f"dashboard refresh failed: {exc}", file=sys.stderr)
        sys.exit(1)
    print(
        f"refreshed {DATA_JS} ({len(data['practices'])} practices, {len(data['codes'])} codes, updated {data['updated_at']})"
    )


if __name__ == "__main__":
    main()
