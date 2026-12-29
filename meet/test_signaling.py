"""Tests for signaling.py / linktoken.py: token check, TURN creds, pairing, relay, limits.
Run: python3 test_signaling.py (needs python3-websockets and python3-cryptography)."""
import asyncio, base64, json, logging, os, secrets, sys, tempfile, time, unittest
from unittest import mock

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
KEY = Ed25519PrivateKey.generate()
PUB_PEM = KEY.public_key().public_bytes(serialization.Encoding.PEM, serialization.PublicFormat.SubjectPublicKeyInfo).decode()
PUB_LINE = "".join(l for l in PUB_PEM.splitlines() if not l.startswith("-----"))
os.environ.update(MEET_PUBLIC_KEY=PUB_LINE, TURN_SECRET="turn", TURN_HOST="meet.test", MEET_PORT="8799")
os.environ.pop("MEET_SECRET", None)
os.environ["THEME_DIR"] = tempfile.mkdtemp(prefix="meet-themes-")
import linktoken
import signaling as s
import websockets

URL = "ws://127.0.0.1:8799"


def token(room, role, exp=None, key=KEY):
    exp = exp or int(time.time()) + 60
    msg = f"{room}.{role}.{exp}"
    return f"{msg}.{linktoken.b64(key.sign((linktoken.PREFIX + msg).encode()))}"


def old_token(room, role, secret="s3cret"):
    exp = int(time.time()) + 60
    return f"{room}.{role}.{exp}.{linktoken.sign_legacy(secret, room, role, exp)}"


class Tokens(unittest.TestCase):
    def test_valid(self):
        self.assertEqual(s.verify(token("A" * 22, "t")), ("A" * 22, "t"))
        self.assertEqual(linktoken.verify(token("A" * 22, "c"), linktoken.load_public_key(PUB_PEM)), ("A" * 22, "c"))

    def test_bad(self):
        room = "A" * 22
        self.assertIsNone(s.verify(token(room, "t", key=Ed25519PrivateKey.generate())))
        self.assertIsNone(s.verify(token(room, "t", exp=int(time.time()) - 1)))
        self.assertIsNone(s.verify(token(room, "t").replace(".t.", ".c.")))  # a client can't become the therapist
        self.assertIsNone(s.verify(token(room, "t").replace("A" * 22, "B" * 22)))
        self.assertIsNone(s.verify(token(room, "t")[:-1] + "!"))
        for junk in ("garbage", "", None, 5, f"{room}.t.{int(time.time()) + 60}.{'A' * 86}"):
            self.assertIsNone(s.verify(junk))

    def test_old_shared_secret_tokens_only_while_secret_is_set(self):
        old = old_token("A" * 22, "t")
        self.assertIsNone(s.verify(old))
        with mock.patch.dict(os.environ, MEET_SECRET="s3cret"):
            self.assertEqual(s.verify(old), ("A" * 22, "t"))
            self.assertIsNone(s.verify(old_token("A" * 22, "t", secret="other")))
            self.assertEqual(s.verify(token("A" * 22, "c")), ("A" * 22, "c"))

    def test_key_must_be_ed25519_public(self):
        private = base64.b64encode(KEY.private_bytes(serialization.Encoding.DER, serialization.PrivateFormat.PKCS8,
                                                     serialization.NoEncryption())).decode()
        for bad in ("", "nonsense", private):
            with self.assertRaises(ValueError):
                linktoken.load_public_key(bad)

    def test_v2_tokens_and_key_rotation(self):
        practice = "01900000-0000-7000-8000-000000000001"
        room = "R" * 22
        k1 = Ed25519PrivateKey.generate()
        k2 = Ed25519PrivateKey.generate()
        exp = int(time.time()) + 60
        make = lambda k, role="t", e=exp: f"{practice}.{room}.{role}.{e}.{linktoken.b64(k.sign(f'{linktoken.PREFIX_V2}{practice}.{room}.{role}.{e}'.encode()))}"
        t1 = make(k1, "t")
        t2 = make(k2, "c")
        active = {"key": k1.public_key()}
        lookup = lambda pid, force=False: active["key"] if pid == practice else None
        self.assertEqual(linktoken.verify_v2(t1, lookup), (practice, room, "t"))
        self.assertIsNone(linktoken.verify_v2(t2, lookup))
        # Rotate key: t1 stops working, t2 starts working
        active["key"] = k2.public_key()
        self.assertIsNone(linktoken.verify_v2(t1, lookup))
        self.assertEqual(linktoken.verify_v2(t2, lookup), (practice, room, "c"))
        # Expired or tampered rejected
        self.assertIsNone(linktoken.verify_v2(make(k2, "c", int(time.time()) - 1), lookup))
        self.assertIsNone(linktoken.verify_v2(t2.replace(".c.", ".t."), lookup))
        # Raw 32-byte key loader round-trip
        raw_b64 = linktoken.b64(k2.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw))
        loaded = linktoken.load_raw_public_key(raw_b64)
        self.assertEqual(linktoken.verify_v2(t2, lambda pid, f=False: loaded), (practice, room, "c"))

    def test_v2_negative_cache_not_bypassed(self):
        practice = "01900000-0000-7000-8000-000000000002"
        room = "N" * 22
        k = Ed25519PrivateKey.generate()
        exp = int(time.time()) + 60
        tok = f"{practice}.{room}.t.{exp}.{linktoken.b64(k.sign(f'{linktoken.PREFIX_V2}{practice}.{room}.t.{exp}'.encode()))}"

        # Direct verify_v2 check: returning None on force=False must not retry with force=True.
        calls = []

        def missing(pid, force=False):
            calls.append((pid, force))
            return None

        self.assertIsNone(linktoken.verify_v2(tok, missing))
        self.assertEqual(calls, [(practice, False)])

        # End-to-end with fetch_practice_key: a 404 is negatively cached and not bypassed.
        s._practice_keys.clear()
        with mock.patch("urllib.request.urlopen", side_effect=s.urllib.error.URLError("404")) as m_open:
            self.assertIsNone(linktoken.verify_v2(tok, s.fetch_practice_key))
            self.assertEqual(m_open.call_count, 1)
            self.assertIsNone(linktoken.verify_v2(tok, s.fetch_practice_key))
            self.assertEqual(m_open.call_count, 1)
        s._practice_keys.clear()

    def test_v2_key_rotation_refreshes_cached_key(self):
        practice = "01900000-0000-7000-8000-000000000003"
        room = "K" * 22
        k1 = Ed25519PrivateKey.generate()
        k2 = Ed25519PrivateKey.generate()
        exp = int(time.time()) + 60
        make = lambda k, role="t": f"{practice}.{room}.{role}.{exp}.{linktoken.b64(k.sign(f'{linktoken.PREFIX_V2}{practice}.{room}.{role}.{exp}'.encode()))}"
        raw = lambda k: linktoken.b64(k.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw))
        current = {"pub": raw(k1)}

        class FakeResp:
            status = 200

            def __init__(self, pub):
                self._body = json.dumps({"public_key": pub}).encode()

            def read(self):
                return self._body

            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

        s._practice_keys.clear()
        with mock.patch("urllib.request.urlopen", side_effect=lambda *a, **kw: FakeResp(current["pub"])) as m_open:
            self.assertEqual(linktoken.verify_v2(make(k1), s.fetch_practice_key), (practice, room, "t"))
            self.assertEqual(m_open.call_count, 1)
            # Rotate key on sync server; cached k1 fails verify -> triggers single force_refresh.
            current["pub"] = raw(k2)
            self.assertEqual(linktoken.verify_v2(make(k2, "c"), s.fetch_practice_key), (practice, room, "c"))
            self.assertEqual(m_open.call_count, 2)
            # Subsequent check uses the refreshed cached k2 without hitting network.
            self.assertEqual(linktoken.verify_v2(make(k2, "t"), s.fetch_practice_key), (practice, room, "t"))
            self.assertEqual(m_open.call_count, 2)
        s._practice_keys.clear()

    def test_practice_key_cache_cap_lru(self):
        self.assertEqual(s.MAX_PRACTICE_KEY_CACHE, 4096)
        s._practice_keys.clear()
        with mock.patch.object(s, "MAX_PRACTICE_KEY_CACHE", 4), \
                mock.patch("urllib.request.urlopen", side_effect=s.urllib.error.URLError("404")):
            for i in range(4):
                s.fetch_practice_key(f"p{i}")
            # Touch p0 so p1 becomes least-recently used.
            s.fetch_practice_key("p0")
            s.fetch_practice_key("p4")
            self.assertEqual(len(s._practice_keys), 4)
            self.assertIn("p0", s._practice_keys)
            self.assertNotIn("p1", s._practice_keys)
            self.assertIn("p4", s._practice_keys)
        s._practice_keys.clear()

    def test_turn(self):
        user = s.ice_servers("turn", "h", "ROOMROOMROOMROOM")[1]["username"]
        self.assertNotIn("ROOM", user)  # the room id must not reach coturn or the wire
        self.assertEqual(user, s.ice_servers("turn", "h", "ROOMROOMROOMROOM")[1]["username"])

    def test_relayable(self):
        self.assertEqual(s.relayable({"type": "offer", "sdp": {"type": "offer", "sdp": "v=0", "x": 1}, "evil": 1}),
                         {"type": "offer", "sdp": {"type": "offer", "sdp": "v=0"}})
        self.assertEqual(s.relayable({"type": "ice", "candidate": {"candidate": "c", "sdpMid": "0", "sdpMLineIndex": 0,
                                                                   "usernameFragment": None, "x": {}}}),
                         {"type": "ice", "candidate": {"candidate": "c", "sdpMid": "0", "sdpMLineIndex": 0}})
        self.assertEqual(s.relayable({"type": "bye", "sdp": "x"}), {"type": "bye"})
        for bad in ([], "offer", {"type": "welcome"}, {"type": "offer", "sdp": "v=0"},
                    {"type": "answer", "sdp": {"type": "offer", "sdp": "v=0"}}, {"type": "ice", "candidate": "c"}):
            self.assertIsNone(s.relayable(bad))


class Relay(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.server = await websockets.serve(s.handler, "127.0.0.1", 8799, max_size=s.MAX_MSG)

    async def asyncTearDown(self):
        self.server.close()
        await self.server.wait_closed()
        self.assertEqual(s.rooms, {})
        self.assertEqual(s.connections, 0)

    async def join(self, ws, room, role, seat=None):
        await ws.send(json.dumps({"token": token(room, role), "seat": seat or secrets.token_urlsafe(16)}))
        welcome = json.loads(await ws.recv())
        self.assertEqual(welcome["type"], "welcome")
        self.assertEqual(welcome["role"], role)
        self.last_theme = json.loads(await ws.recv())
        self.assertEqual(self.last_theme["type"], "theme")
        return json.loads(await ws.recv())["type"]

    async def pair(self, t, c, room, seat=None):
        """Therapist first, then the client: it waits in the lobby until the therapist lets it in."""
        self.assertEqual(await self.join(t, room, "t"), "waiting")
        self.assertEqual(await self.join(c, room, "c", seat=seat), "lobby")
        self.assertEqual(json.loads(await t.recv()), {"type": "knock"})
        await t.send(json.dumps({"type": "admit"}))
        self.assertEqual(json.loads(await t.recv()), {"type": "ready"})
        self.assertEqual(json.loads(await c.recv()), {"type": "ready"})

    async def test_pair_and_relay(self):
        room = "B" * 22
        offer = {"type": "offer", "sdp": {"type": "offer", "sdp": "v=0"}}
        async with websockets.connect(URL) as t, websockets.connect(URL) as c:
            await self.pair(t, c, room)
            await t.send(json.dumps({**offer, "evil": 1}))
            self.assertEqual(json.loads(await c.recv()), offer)
            await t.send("not json")
            await t.send(json.dumps({"type": "welcome", "role": "t"}))  # server-only types are not relayed
            await t.send(json.dumps({"type": "bye"}))
            self.assertEqual(json.loads(await c.recv()), {"type": "bye"})
        async with websockets.connect(URL) as x:
            await x.send(json.dumps({"token": token(room, "t", key=Ed25519PrivateKey.generate())}))
            self.assertEqual(json.loads(await x.recv())["reason"], "invalid")
        async with websockets.connect(URL) as x:
            await x.send(json.dumps(["no", "dict"]))
            self.assertEqual(json.loads(await x.recv())["reason"], "invalid")

    async def test_room_holds_two_and_rooms_are_separate(self):
        room = "C" * 22
        async with websockets.connect(URL) as t, websockets.connect(URL) as c, websockets.connect(URL) as c2, \
                websockets.connect(URL) as stranger:
            await self.pair(t, c, room, seat="S" * 22)
            self.assertEqual(await self.join(stranger, "D" * 22, "c"), "waiting")
            self.assertEqual(await self.join(c2, room, "c", seat="S" * 22), "ready")  # same browser again: takes its seat back
            self.assertEqual(json.loads(await c.recv()), {"type": "error", "reason": "replaced"})
            self.assertEqual(set(s.rooms[room]), {"t", "c"})
            self.assertEqual(json.loads(await t.recv())["type"], "ready")
            await t.send(json.dumps({"type": "bye"}))
            self.assertEqual(json.loads(await c2.recv()), {"type": "bye"})
            with self.assertRaises(asyncio.TimeoutError):  # nothing leaks into another room
                await asyncio.wait_for(stranger.recv(), 0.2)

    async def test_taken_seat_refuses_others(self):
        room = "F" * 22
        async with websockets.connect(URL) as t, websockets.connect(URL) as c, websockets.connect(URL) as x, \
                websockets.connect(URL) as y:
            await self.pair(t, c, room)
            await x.send(json.dumps({"token": token(room, "c"), "seat": "X" * 22}))
            self.assertEqual(json.loads(await x.recv()), {"type": "error", "reason": "occupied"})
            await y.send(json.dumps({"token": token(room, "t")}))  # no seat key at all
            self.assertEqual(json.loads(await y.recv()), {"type": "error", "reason": "occupied"})
            await t.send(json.dumps({"type": "bye"}))
            self.assertEqual(json.loads(await c.recv()), {"type": "bye"})  # the first two still talk

    async def test_therapist_removes_client(self):
        room = "G" * 22
        async with websockets.connect(URL) as t, websockets.connect(URL) as c:
            await self.pair(t, c, room, seat="K" * 22)
            await c.send(json.dumps({"type": "kick"}))  # the client can't remove the therapist
            await c.send(json.dumps({"type": "bye"}))
            self.assertEqual(json.loads(await t.recv()), {"type": "bye"})
            await t.send(json.dumps({"type": "kick"}))
            self.assertEqual(json.loads(await c.recv()), {"type": "error", "reason": "removed"})
            self.assertEqual(json.loads(await t.recv()), {"type": "kicked"})
            self.assertEqual(set(s.rooms[room]), {"t"})
        async with websockets.connect(URL) as t, websockets.connect(URL) as again, websockets.connect(URL) as new:
            await self.join(t, room, "t")
            await again.send(json.dumps({"token": token(room, "c"), "seat": "K" * 22}))
            self.assertEqual(json.loads(await again.recv()), {"type": "error", "reason": "removed"})
            self.assertEqual(await self.join(new, room, "c"), "lobby")  # someone else may take the seat, and wait
        s.bans.clear()

    async def test_theme(self):
        room = "T" * 22
        jpeg = "data:image/jpeg;base64," + base64.b64encode(b"\xff\xd8\xff" + b"x" * 100).decode()
        async with websockets.connect(URL) as t, websockets.connect(URL) as c:
            await self.join(t, room, "t")
            self.assertEqual(self.last_theme, {"type": "theme"})  # nothing stored yet
            await self.join(c, room, "c")
            await t.recv()  # knock: the look reaches a waiting client too
            await c.send(json.dumps({"type": "theme", "color": "#000000", "bg": "schlicht"}))  # client can't
            await t.send(json.dumps({"type": "theme", "color": "#123ABC", "bg": "bild", "hash": "h"}))
            self.assertEqual(json.loads(await t.recv()), {"type": "theme-need-image"})
            await t.send(json.dumps({"type": "theme", "color": "#123ABC", "bg": "bild", "image": jpeg}))
            got = json.loads(await c.recv())
            self.assertEqual((got["type"], got["color"], got["bg"], got["image"]), ("theme", "#123abc", "bild", jpeg))
            await t.send(json.dumps({"type": "theme", "color": "#123ABC", "bg": "bild", "hash": got["hash"]}))
            self.assertEqual(json.loads(await c.recv())["image"], jpeg)  # same picture: no need to send it again
            await t.send(json.dumps({"type": "theme", "color": "red", "bg": "wiese"}))  # bad colour: ignored
            await t.send(json.dumps({"type": "theme", "color": "#000000", "bg": "bild",
                                     "image": "data:image/jpeg;base64," + base64.b64encode(b"GIF89a").decode()}))
        async with websockets.connect(URL) as p:  # page opened before joining: sees the look, takes no seat
            await p.send(json.dumps({"token": token(room, "c"), "peek": True}))
            got = json.loads(await p.recv())
            self.assertEqual((got["color"], got["bg"]), ("#123abc", "bild"))
            self.assertNotIn(room, s.rooms)
        async with websockets.connect(URL) as t:
            await self.join(t, room, "t")
            await t.send(json.dumps({"type": "theme", "color": "#939455", "bg": "wiese", "text": "x" * 301}))  # too long
            await t.send(json.dumps({"type": "theme", "color": "#939455", "bg": "wiese", "text": " Gleich da!\x07\nBis dann "}))
            await asyncio.sleep(0.05)
        self.assertEqual(s.load_theme(room), {"type": "theme", "color": "#939455", "bg": "wiese", "hash": "",
                                              "text": "Gleich da!\nBis dann"})
        self.assertFalse(os.path.exists(s.theme_path(room, ".jpg")))
        self.assertTrue(all(len(n.split(".")[0]) == 32 and room not in n for n in os.listdir(s.theme_dir())))

    async def test_peer_left(self):
        room = "E" * 22
        async with websockets.connect(URL) as t:
            await self.join(t, room, "t")
            async with websockets.connect(URL) as c:
                await self.join(c, room, "c")
                await t.recv()  # knock
            self.assertEqual(json.loads(await t.recv()), {"type": "peer-left"})

    async def test_waiting_room(self):
        room = "W" * 22
        offer = {"type": "offer", "sdp": {"type": "offer", "sdp": "v=0"}}
        async with websockets.connect(URL) as c, websockets.connect(URL) as t:
            self.assertEqual(await self.join(c, room, "c", seat="L" * 22), "waiting")  # therapist not there yet
            self.assertEqual(await self.join(t, room, "t"), "knock")
            self.assertEqual(json.loads(await c.recv()), {"type": "lobby"})
            await c.send(json.dumps({"type": "admit"}))  # the client can't let itself in
            await c.send(json.dumps(offer))  # nothing passes while it waits, either way
            await t.send(json.dumps(offer))
            with self.assertRaises(asyncio.TimeoutError):
                await asyncio.wait_for(t.recv(), 0.2)
            with self.assertRaises(asyncio.TimeoutError):
                await asyncio.wait_for(c.recv(), 0.2)
            await t.send(json.dumps({"type": "admit"}))
            self.assertEqual(json.loads(await t.recv()), {"type": "ready"})
            self.assertEqual(json.loads(await c.recv()), {"type": "ready"})
            await t.send(json.dumps(offer))
            self.assertEqual(json.loads(await c.recv()), offer)
        async with websockets.connect(URL) as t, websockets.connect(URL) as c:  # dropped connection: straight back in
            self.assertEqual(await self.join(t, room, "t"), "waiting")
            self.assertEqual(await self.join(c, room, "c", seat="L" * 22), "ready")
            self.assertEqual(json.loads(await t.recv()), {"type": "ready"})
            await c.send(json.dumps({"type": "bye"}))  # hung up: next time it waits again
            self.assertEqual(json.loads(await t.recv()), {"type": "bye"})
        async with websockets.connect(URL) as t, websockets.connect(URL) as c:
            await self.join(t, room, "t")
            self.assertEqual(await self.join(c, room, "c", seat="L" * 22), "lobby")
            await t.recv()  # knock
        with mock.patch.object(s, "ADMIT_TTL", 0.3):  # an admission runs out
            async with websockets.connect(URL) as t, websockets.connect(URL) as c:
                await self.pair(t, c, room, seat="M" * 22)
            await asyncio.sleep(0.4)
            async with websockets.connect(URL) as t, websockets.connect(URL) as c:
                await self.join(t, room, "t")
                self.assertEqual(await self.join(c, room, "c", seat="M" * 22), "lobby")
        s.admitted.clear()

    async def test_message_size_limit(self):
        async with websockets.connect(URL) as t:
            await self.join(t, "F" * 22, "t")
            await t.send("x" * (s.MAX_MSG + 1))
            with self.assertRaises(websockets.ConnectionClosed):
                await t.recv()

    async def test_message_rate_limit(self):
        with mock.patch.object(s, "MSG_RATE", 5):
            async with websockets.connect(URL) as t:
                await self.join(t, "G" * 22, "t")
                for _ in range(6):
                    await t.send(json.dumps({"type": "bye"}))
                self.assertEqual(json.loads(await t.recv()), {"type": "error", "reason": "rate"})
                with self.assertRaises(websockets.ConnectionClosed):
                    await t.recv()

    async def test_connection_limit(self):
        with mock.patch.object(s, "MAX_CONNECTIONS", 1):
            async with websockets.connect(URL) as t:
                await self.join(t, "H" * 22, "t")
                async with websockets.connect(URL) as x:
                    self.assertEqual(json.loads(await x.recv()), {"type": "error", "reason": "busy"})

    async def test_nothing_about_a_call_is_logged(self):
        room = "J" * 22
        with self.assertNoLogs(level=logging.INFO):
            async with websockets.connect(URL) as t, websockets.connect(URL) as c:
                await self.join(t, room, "t")
                await self.join(c, room, "c")
            await asyncio.sleep(0.05)


if __name__ == "__main__":
    unittest.main()
