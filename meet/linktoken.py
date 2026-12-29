"""EasyPrax meet: check the signed room token of a video link (no network code; used by signaling.py).

Two token versions are accepted:
- v1 (Django app, operator key): "<room>.<role>.<exp>.<sig>", signed over
  "easyprax-meet-v1:<room>.<role>.<exp>". Stays valid until existing links expire.
- v2 (easyPrax 2, per-practice key): "<practice>.<room>.<role>.<exp>.<sig>", signed over
  "easyprax-meet-v2:<practice>.<room>.<role>.<exp>" with that practice's Ed25519 key
  (looked up by `practice_key_fn(practice_id)`).

Role is "t" (therapist) or "c" (client); exp = Unix time in seconds; sig = base64url (86 chars).
Transition only: when a legacy secret is passed, old v1 HMAC tokens are accepted too.

Needs python3-cryptography.
"""
import base64
import hashlib
import hmac
import re
import time

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
from cryptography.hazmat.primitives.serialization import load_der_public_key, load_pem_public_key

PREFIX = "easyprax-meet-v1:"
PREFIX_V2 = "easyprax-meet-v2:"
TOKEN_RE = re.compile(r"^([A-Za-z0-9_-]{16,64})\.([tc])\.(\d{1,12})\.([A-Za-z0-9_-]{86}|[A-Za-z0-9_-]{32})$")
TOKEN_V2_RE = re.compile(
    r"^([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\.([A-Za-z0-9_-]{16,64})\.([tc])\.(\d{1,12})\.([A-Za-z0-9_-]{86})$"
)


def b64(data):
    return base64.urlsafe_b64encode(data).decode().rstrip("=")


def load_public_key(text):
    """Ed25519 public key from a PEM file's text or from its one-line base64 body."""
    text = (text or "").strip()
    if "BEGIN" in text:
        key = load_pem_public_key(text.encode())
    else:
        key = load_der_public_key(base64.b64decode(text, validate=True))
    if not isinstance(key, Ed25519PublicKey):
        raise ValueError("link key must be an Ed25519 public key")
    return key


def load_raw_public_key(raw_b64):
    """Ed25519 public key from 32 raw bytes encoded as base64url (no padding) or standard base64."""
    if not isinstance(raw_b64, str) or not raw_b64.strip():
        return None
    padded = raw_b64.strip() + "=" * (-len(raw_b64.strip()) % 4)
    try:
        raw = base64.urlsafe_b64decode(padded)
        if len(raw) != 32:
            return None
        return Ed25519PublicKey.from_public_bytes(raw)
    except ValueError:
        return None


def sign_legacy(secret, room, role, exp):
    return b64(hmac.new(secret.encode(), f"{room}.{role}.{exp}".encode(), hashlib.sha256).digest())[:32]


def verify(token, public_key, legacy_secret="", now=None):
    """Return (room, role) for a valid, unexpired v1 token, else None."""
    m = TOKEN_RE.match(token) if isinstance(token, str) else None
    if not m:
        return None
    room, role, exp, sig = m.groups()
    if int(exp) < (now or time.time()):
        return None
    if len(sig) == 32:
        if not legacy_secret or not hmac.compare_digest(sig, sign_legacy(legacy_secret, room, role, exp)):
            return None
        return room, role
    if public_key is None:
        return None
    try:
        public_key.verify(base64.urlsafe_b64decode(sig + "=="), f"{PREFIX}{room}.{role}.{exp}".encode())
    except (InvalidSignature, ValueError):
        return None
    return room, role


def verify_v2(token, practice_key_fn, now=None):
    """Return (practice_id, room, role) for a valid, unexpired v2 token, else None.

    `practice_key_fn(practice_id, force_refresh=False)` returns an Ed25519PublicKey or None.
    On signature failure, retries once with `force_refresh=True` in case the practice just rotated its key.
    """
    m = TOKEN_V2_RE.match(token) if isinstance(token, str) else None
    if not m:
        return None
    practice_id, room, role, exp, sig = m.groups()
    if int(exp) < (now or time.time()):
        return None
    try:
        sig_bytes = base64.urlsafe_b64decode(sig + "==")
    except ValueError:
        return None
    payload = f"{PREFIX_V2}{practice_id}.{room}.{role}.{exp}".encode()
    key = practice_key_fn(practice_id, False)
    if key is None:
        return None
    try:
        key.verify(sig_bytes, payload)
        return practice_id, room, role
    except InvalidSignature:
        pass
    except ValueError:
        return None
    # Signature mismatch with cached key: retry once bypassing cache in case of key rotation.
    refreshed = practice_key_fn(practice_id, True)
    if refreshed is None:
        return None
    try:
        refreshed.verify(sig_bytes, payload)
        return practice_id, room, role
    except (InvalidSignature, ValueError):
        return None
