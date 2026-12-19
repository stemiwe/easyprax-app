"""EasyPrax meet: check the signed room token of a video link (no network code; used by signaling.py).

Token = "<room>.<role>.<exp>.<sig>", role "t" (therapist) or "c" (client), exp = Unix time.
sig = base64url(Ed25519 signature over "easyprax-meet-v1:<room>.<role>.<exp>"), 86 characters.
The EasyPrax app (server `pt`) signs with the private key; this box only has the public key, so it
can check links but never make one.

Transition only: when a legacy secret is passed, the old tokens are accepted too
(sig = base64url(HMAC-SHA256(secret, "<room>.<role>.<exp>"))[:32]).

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
TOKEN_RE = re.compile(r"^([A-Za-z0-9_-]{16,64})\.([tc])\.(\d{1,12})\.([A-Za-z0-9_-]{86}|[A-Za-z0-9_-]{32})$")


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


def sign_legacy(secret, room, role, exp):
    return b64(hmac.new(secret.encode(), f"{room}.{role}.{exp}".encode(), hashlib.sha256).digest())[:32]


def verify(token, public_key, legacy_secret="", now=None):
    """Return (room, role) for a valid, unexpired token, else None."""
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
    try:
        public_key.verify(base64.urlsafe_b64decode(sig + "=="), f"{PREFIX}{room}.{role}.{exp}".encode())
    except (InvalidSignature, ValueError):
        return None
    return room, role
