#!/usr/bin/env python3
"""EasyPrax meet: WebRTC signalling for 1:1 video calls (meet.easyprax.at).

Pairs exactly two browsers per room (role "t" = therapist, "c" = client) and relays their SDP/ICE
messages. Audio/video never pass through here: it flows peer-to-peer (DTLS-SRTP), or via coturn
when a direct path fails. Nothing is stored; rooms live only in memory while someone is connected.

Access: the EasyPrax app signs links with an Ed25519 private key that never comes here; this server
checks them with MEET_PUBLIC_KEY (format: linktoken.py). The browser sends the token as the first
message; it never appears in a URL path or log (the link carries it in the #fragment).
TURN credentials follow coturn's use-auth-secret scheme with TURN_SECRET (only on this server).

What this server sees while a call runs: the room id and role, and the relayed SDP/ICE (the peers'
IP addresses and DTLS fingerprints). It writes none of it to disk or to the log: the only log lines
are start-up errors and tracebacks without message contents. Whoever controls this server could
still swap the fingerprints and sit in the middle of a call; the join page shows a safety code
(derived from the fingerprints) that both sides can compare to rule that out.

Seats: one per role, first come first served. The browser sends a random seat key (kept in its
localStorage) with the token; the same key may take its seat back (reload, reconnect), any other key is
refused while the seat is taken ("occupied"). Dead connections free their seat after the ping timeout.
The therapist can remove the client ("kick"): that connection is closed and its seat key barred from the
room for BAN_TTL (memory only); a stranger who clears the key gets around that, so the page then tells
the therapist to make a new link in EasyPrax, which ends the old link for good.

Waiting room: the client never gets into the call on its own. While the therapist is away it waits
("waiting"); once both are there, the client sits in the lobby ("lobby") and the therapist is told ("knock")
until she lets it in ("admit") or removes it ("kick"). Only then are both told "ready", and only an admitted
pair has its SDP/ICE relayed. The admission belongs to that client's seat key for ADMIT_TTL (memory only), so a
dropped connection or a reload comes straight back; hanging up ("bye", either side) or a kick ends it.

Look (theme): the therapist sets a colour, a background (preset or own JPEG) and a short welcome text
for waiting clients (MAX_TEXT characters, shown as plain text) on the join page; it is
kept per room on disk (THEME_DIR, file names = hash of the room id, nothing else about the call) and sent
to both sides, also to a client who only opens the page ("peek") and waits. It is the practice's look,
never client data. Theme files untouched for THEME_KEEP_DAYS are deleted at start.

Limits: 2 peers per room (one per role), MAX_MSG bytes per message, MSG_RATE
messages per connection per RATE_WINDOW seconds, MAX_CONNECTIONS in total; nginx limits per IP.

Env: MEET_PUBLIC_KEY (base64 body of server/link-public-key.pem), TURN_SECRET, TURN_HOST
(e.g. meet.easyprax.at), MEET_PORT (default 8081). MEET_SECRET only during the move away from the
old shared-secret links: while set, those are accepted too.
Needs python3-websockets (>= 13) and python3-cryptography.
"""
import asyncio
import base64
import binascii
from collections import OrderedDict
import hashlib
import hmac
import json
import logging
import os
import re
import secrets
import threading
import time
import urllib.error
import urllib.request

import websockets

import linktoken

TURN_TTL = 6 * 3600
MEET_KEY_CACHE_TTL = 60  # seconds to cache per-practice public keys from the sync server
MAX_PRACTICE_KEY_CACHE = 4096
MAX_MSG = 64 * 1024
MAX_THEME_MSG = 1024 * 1024  # only the therapist's theme message may be this big (it carries the picture)
MAX_IMAGE = 700 * 1024
MAX_THEME_WRITES = 30
THEME_KEEP_DAYS = 400
BACKGROUNDS = {"wiese", "schlicht", "bild"}
MAX_TEXT = 300
COLOR_RE = re.compile(r"^#[0-9a-fA-F]{6}$")
THEME_START = re.compile(r'\{\s*"type"\s*:\s*"theme"')
MAX_CONNECTIONS = 400
MSG_RATE = 300
RATE_WINDOW = 10
HELLO_TIMEOUT = 10
RELAYED = {"offer", "answer", "ice", "bye"}
BAN_TTL = 12 * 3600
ADMIT_TTL = 4 * 3600
SEAT_RE = re.compile(r"^[A-Za-z0-9_-]{16,64}$")

rooms = {}  # room id -> {role: websocket}
seats = {}  # websocket -> seat key
bans = {}  # room id -> {seat key: expiry (monotonic)}
admitted = {}  # room id -> (client seat key, expiry (monotonic)): let in by the therapist
connections = 0
_public_key = None
_practice_keys = OrderedDict()  # practice_id -> (Ed25519PublicKey | None, expires_monotonic)
_practice_keys_lock = threading.Lock()

logging.getLogger("websockets").setLevel(logging.ERROR)  # no per-connection lines in the journal


def public_key():
    global _public_key
    if _public_key is None:
        raw = os.environ.get("MEET_PUBLIC_KEY", "").strip()
        _public_key = linktoken.load_public_key(raw) if raw else None
    return _public_key


def fetch_practice_key(practice_id, force_refresh=False):
    """Fetch and cache a practice's Ed25519 public key from the local sync server (`SYNC_URL`)."""
    now = time.monotonic()
    if not force_refresh:
        with _practice_keys_lock:
            cached = _practice_keys.get(practice_id)
            if cached and cached[1] > now:
                _practice_keys.move_to_end(practice_id)
                return cached[0]
    base = os.environ.get("SYNC_URL", "http://127.0.0.1:8787").strip().rstrip("/")
    if not base:
        return None
    url = f"{base}/v1/meet-key/{practice_id}"
    key = None
    try:
        with urllib.request.urlopen(url, timeout=3) as resp:
            if resp.status == 200:
                body = json.loads(resp.read().decode())
                key = linktoken.load_raw_public_key(body.get("public_key", ""))
    except (urllib.error.URLError, ValueError, OSError):
        key = None
    with _practice_keys_lock:
        _practice_keys[practice_id] = (key, time.monotonic() + MEET_KEY_CACHE_TTL)
        _practice_keys.move_to_end(practice_id)
        while len(_practice_keys) > MAX_PRACTICE_KEY_CACHE:
            _practice_keys.popitem(last=False)
    return key


def theme_dir():
    return os.environ.get("THEME_DIR") or os.environ.get("STATE_DIRECTORY") or "/var/lib/easyprax-meet"


def theme_path(room, ext):
    return os.path.join(theme_dir(), hashlib.sha256(b"easyprax-meet-room:" + room.encode()).hexdigest()[:32] + ext)


def load_theme(room):
    """The room's stored theme as a message for the browser, or None."""
    try:
        with open(theme_path(room, ".json")) as f:
            meta = json.load(f)
        msg = {"type": "theme", "color": meta["color"], "bg": meta["bg"], "hash": meta.get("hash", ""),
               "text": meta.get("text", "")}
        if meta["bg"] == "bild":
            with open(theme_path(room, ".jpg"), "rb") as f:
                msg["image"] = "data:image/jpeg;base64," + base64.b64encode(f.read()).decode()
        return msg
    except (OSError, ValueError, KeyError, TypeError):
        return None


def save_theme(room, msg):
    """Check and store a theme sent by the therapist. Returns the stored theme message, "need-image" when
    the picture is missing (the browser then sends it), or None when the message is not acceptable."""
    color, bg, digest, text = msg.get("color"), msg.get("bg"), msg.get("hash", ""), msg.get("text", "")
    if not (isinstance(color, str) and COLOR_RE.match(color) and bg in BACKGROUNDS and isinstance(digest, str)
            and isinstance(text, str)):
        return None
    text = "".join(ch for ch in text if ch == "\n" or ch >= " ").strip()
    if len(text) > MAX_TEXT:
        return None
    current = load_theme(room) or {}
    if bg == "bild":
        image = msg.get("image")
        if image is None:
            if current.get("bg") != "bild" or current.get("hash") != digest:
                return "need-image"
            data = None
        else:
            if not isinstance(image, str) or not image.startswith("data:image/jpeg;base64,"):
                return None
            b64 = image.split(",", 1)[1]
            try:
                data = base64.b64decode(b64, validate=True)
            except (ValueError, binascii.Error):
                return None
            if len(data) > MAX_IMAGE or not data.startswith(b"\xff\xd8\xff"):
                return None
            digest = hashlib.sha256(b64.encode()).hexdigest()
    os.makedirs(theme_dir(), mode=0o700, exist_ok=True)
    if bg == "bild" and data is not None:
        write_atomic(theme_path(room, ".jpg"), data)
    elif bg != "bild":
        digest = ""
        try:
            os.remove(theme_path(room, ".jpg"))
        except FileNotFoundError:
            pass
    write_atomic(theme_path(room, ".json"), json.dumps({"color": color.lower(), "bg": bg, "hash": digest, "text": text}).encode())
    return load_theme(room)


def write_atomic(path, data):
    tmp = path + ".tmp"
    with open(tmp, "wb") as f:
        f.write(data)
    os.replace(tmp, path)


def prune_themes(now=None):
    cutoff = (now or time.time()) - THEME_KEEP_DAYS * 86400
    try:
        names = os.listdir(theme_dir())
    except OSError:
        return
    for name in names:
        path = os.path.join(theme_dir(), name)
        try:
            if os.path.getmtime(path) < cutoff:
                os.remove(path)
        except OSError:
            pass


def is_admitted(room):
    """True when the client now in the room was let in by the therapist (and that has not run out)."""
    entry = admitted.get(room)
    if entry and entry[1] <= time.monotonic():
        admitted.pop(room, None)
        entry = None
    client = rooms.get(room, {}).get("c")
    return bool(entry and client is not None and seats.get(client) == entry[0])


async def pair_up(room):
    """Both seats taken: an admitted client goes straight in, any other waits in the lobby for the therapist."""
    peers = rooms.get(room, {})
    if "t" not in peers or "c" not in peers:
        return
    if is_admitted(room):
        for peer in (peers["t"], peers["c"]):
            await send(peer, type="ready")
    else:
        await send(peers["c"], type="lobby")
        await send(peers["t"], type="knock")


def verify(token, now=None):
    """Return (room, role) for a valid, unexpired v1 token, else None."""
    return linktoken.verify(token, public_key(), os.environ.get("MEET_SECRET", ""), now)


def verify_any(token, now=None):
    """Verify v1 or v2 token. Returns (room_key, role, theme_key) or None.

    v1: room_key = room, theme_key = room (per-room look, Django app).
    v2: room_key = "<practice>:<room>", theme_key = "practice:<practice>" (per-practice look, easyPrax 2).
    """
    v2 = linktoken.verify_v2(token, fetch_practice_key, now)
    if v2:
        practice_id, room, role = v2
        return f"{practice_id}:{room}", role, f"practice:{practice_id}"
    v1 = verify(token, now)
    if v1:
        room, role = v1
        return room, role, room
    return None


def ice_servers(turn_secret, host, room, now=None):
    # coturn sees and may log the user name, and it crosses the network in clear: never put the room id in it
    alias = hmac.new(turn_secret.encode(), b"room:" + room.encode(), hashlib.sha256).hexdigest()[:16]
    user = f"{int(now or time.time()) + TURN_TTL}:{alias}"
    password = base64.b64encode(hmac.new(turn_secret.encode(), user.encode(), hashlib.sha1).digest()).decode()
    return [
        {"urls": [f"stun:{host}:3478"]},
        {"urls": [f"turn:{host}:3478?transport=udp", f"turn:{host}:3478?transport=tcp", f"turns:{host}:5349?transport=tcp"],
         "username": user, "credential": password},
    ]


def relayable(msg):
    """The part of a peer's message that is passed on, or None when it isn't a well-formed signal."""
    if not isinstance(msg, dict) or msg.get("type") not in RELAYED:
        return None
    kind = msg["type"]
    if kind in ("offer", "answer"):
        sdp = msg.get("sdp")
        if not isinstance(sdp, dict) or sdp.get("type") != kind or not isinstance(sdp.get("sdp"), str):
            return None
        return {"type": kind, "sdp": {"type": kind, "sdp": sdp["sdp"]}}
    if kind == "ice":
        cand = msg.get("candidate")
        if not isinstance(cand, dict) or not isinstance(cand.get("candidate"), str):
            return None
        return {"type": kind, "candidate": {k: cand[k] for k in ("candidate", "sdpMid", "sdpMLineIndex", "usernameFragment")
                                            if isinstance(cand.get(k), (str, int)) and not isinstance(cand.get(k), bool)}}
    return {"type": kind}


async def send(ws, **msg):
    try:
        await ws.send(json.dumps(msg))
    except websockets.ConnectionClosed:
        pass


async def handler(ws):
    global connections
    if connections >= MAX_CONNECTIONS:
        await send(ws, type="error", reason="busy")
        return
    connections += 1
    try:
        await session(ws)
    finally:
        connections -= 1


async def session(ws):
    try:
        hello = json.loads(await asyncio.wait_for(ws.recv(), HELLO_TIMEOUT))
    except (asyncio.TimeoutError, ValueError, websockets.ConnectionClosed):
        return
    joined = await asyncio.to_thread(verify_any, hello.get("token")) if isinstance(hello, dict) else None
    if not joined:
        await send(ws, type="error", reason="invalid")
        return
    room, role, theme_key = joined
    if hello.get("peek"):  # page just opened: show the look while waiting, take no seat
        await send(ws, **(load_theme(theme_key) or {"type": "theme"}))
        return
    other = "c" if role == "t" else "t"
    seat = hello.get("seat")
    if not isinstance(seat, str) or not SEAT_RE.match(seat):
        seat = secrets.token_urlsafe(16)  # old page without a seat key: may only take a free seat
    now = time.monotonic()
    room_bans = bans.get(room, {})
    for key in [k for k, exp in room_bans.items() if exp <= now]:
        del room_bans[key]
    if not room_bans:
        bans.pop(room, None)
    if seat in room_bans:
        await send(ws, type="error", reason="removed")
        return
    peers = rooms.setdefault(room, {})
    old = peers.get(role)
    if old and seats.get(old) != seat:  # someone else holds this seat: nobody may push in
        await send(ws, type="error", reason="occupied")
        return
    peers[role] = ws
    seats[ws] = seat
    if old:  # same browser again (reload, reconnect): it takes its seat back
        await send(old, type="error", reason="replaced")
        await old.close()
    await send(ws, type="welcome", role=role,
               iceServers=ice_servers(os.environ["TURN_SECRET"], os.environ["TURN_HOST"], room))
    await send(ws, **(load_theme(theme_key) or {"type": "theme"}))
    if other in peers:
        await pair_up(room)
    else:
        await send(ws, type="waiting")
    window, count, theme_writes = time.monotonic(), 0, 0
    try:
        async for raw in ws:
            if not isinstance(raw, str):
                continue
            if len(raw) > MAX_MSG and not (role == "t" and THEME_START.match(raw)):
                break  # oversized: only the therapist's theme message may be big
            now = time.monotonic()
            if now - window > RATE_WINDOW:
                window, count = now, 0
            count += 1
            if count > MSG_RATE:
                await send(ws, type="error", reason="rate")
                break
            try:
                data = json.loads(raw)
            except ValueError:
                continue
            if role == "t" and isinstance(data, dict) and data.get("type") == "kick":
                await kick(room)
                continue
            if role == "t" and isinstance(data, dict) and data.get("type") == "admit":
                client = rooms.get(room, {}).get("c")
                if client is not None and not is_admitted(room):
                    admitted[room] = (seats.get(client), time.monotonic() + ADMIT_TTL)
                    await pair_up(room)
                continue
            if role == "t" and isinstance(data, dict) and data.get("type") == "theme":
                theme_writes += 1
                if theme_writes > MAX_THEME_WRITES:
                    continue
                stored = save_theme(theme_key, data)
                if stored == "need-image":
                    await send(ws, type="theme-need-image")
                elif stored:
                    target = rooms.get(room, {}).get(other)
                    if target:
                        await send(target, **stored)
                continue
            msg = relayable(data)
            if not msg or not is_admitted(room):  # nothing passes between therapist and a client still waiting
                continue
            if msg["type"] == "bye":  # hung up: next time the therapist lets the client in again
                admitted.pop(room, None)
            target = rooms.get(room, {}).get(other)
            if target:
                await send(target, **msg)
    except websockets.ConnectionClosed:
        pass
    finally:
        seats.pop(ws, None)
        peers = rooms.get(room, {})
        if peers.get(role) is ws:
            del peers[role]
            if other in peers:
                await send(peers[other], type="peer-left")
            if not peers:
                rooms.pop(room, None)


async def kick(room):
    """Therapist removes the client: close its connection and bar its seat key from this room."""
    peers = rooms.get(room, {})
    client = peers.pop("c", None)
    if client is None:
        return
    seat = seats.pop(client, None)
    admitted.pop(room, None)
    if seat:
        bans.setdefault(room, {})[seat] = time.monotonic() + BAN_TTL
    await send(client, type="error", reason="removed")
    await client.close()
    if "t" in peers:
        await send(peers["t"], type="kicked")


async def main():
    public_key()  # fail at start, not at the first call, when the key is missing or broken
    prune_themes()
    port = int(os.environ.get("MEET_PORT", "8081"))
    async with websockets.serve(handler, "127.0.0.1", port, max_size=MAX_THEME_MSG, ping_interval=10, ping_timeout=10,
                                open_timeout=HELLO_TIMEOUT):
        await asyncio.Future()


if __name__ == "__main__":
    asyncio.run(main())
