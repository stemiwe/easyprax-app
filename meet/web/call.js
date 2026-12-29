// easyPrax meet: 1:1 WebRTC call. The link's #fragment is the signed room token (never sent in a URL).
"use strict";
const $ = (id) => document.getElementById(id);
const token = decodeURIComponent(location.hash.slice(1));
const validLink = /^(?:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\.)?[\w-]+\.[tc]\.\d+\.[\w-]+$/.test(token);
const parts = token.split(".");
const myRole = validLink ? (parts.length === 5 ? parts[2] : parts[1]) : null;  // the server checks it; here it only picks the buttons
const statusEl = $("status");
const canShare = !!(navigator.mediaDevices && navigator.mediaDevices.getDisplayMedia);  // not on phones
let ws = null, pc = null, stream = null, role = null, iceServers = [], pending = [], left = false, retry = 0;
let screenTrack = null, videoSender = null;

const say = (text) => { statusEl.textContent = text; };
const waitText = () => role === "t" ? "Warten auf Ihre:n Klient:in …" : "Warten auf Ihre:n Therapeut:in …";
const TITLE = document.title;
const send = (msg) => { if (ws && ws.readyState === 1) ws.send(JSON.stringify(msg)); };
const randomKey = () => Array.from(crypto.getRandomValues(new Uint8Array(18)), (b) => b.toString(16).padStart(2, "0")).join("");
const store = {
  get(k) { try { return localStorage.getItem(k); } catch (e) { return null; } },
  set(k, v) { try { localStorage.setItem(k, v); return true; } catch (e) { return false; } },
};

// Seat key: random, kept per link in this browser, so a reload or reconnect gets the seat back while
// anyone else with the same link is refused as long as the seat is taken.
const seatKey = (() => {
  const name = "easyprax-meet-seat:" + parts.slice(0, parts.length === 5 ? 3 : 2).join(".");
  let key = store.get(name);
  if (!key) { key = randomKey(); store.set(name, key); }
  return key;
})();

if (!validLink) {
  say("Dieser Link ist unvollständig. Bitte den ganzen Link aus der E-Mail öffnen.");
  $("join").hidden = true;
}

// ---------------------------------------------------------------- look (theme)
// The therapist picks colour + background; the server keeps it per room and shows it to the client too,
// already while waiting. The therapist's browser also keeps it, and brings it into every room it opens.
const DEFAULT_THEME = { color: "#939455", bg: "wiese", image: "", hash: "", text: "" };
const THEME_KEY = "easyprax-meet-theme";
let theme = { ...DEFAULT_THEME };
let themePushed = false;

function applyTheme(t) {
  theme = { ...DEFAULT_THEME, ...t };
  document.documentElement.style.setProperty("--primary", theme.color);
  const stage = $("stage");
  stage.classList.toggle("bg-schlicht", theme.bg === "schlicht");
  stage.classList.toggle("bg-bild", theme.bg === "bild" && !!theme.image);
  stage.style.backgroundImage = theme.bg === "bild" && theme.image ? `url("${theme.image}")` : "";
  $("color").value = theme.color;
  if (document.activeElement !== $("text")) $("text").value = theme.text;
  showWelcome();
  for (const b of document.querySelectorAll("#theme [data-bg]")) b.classList.toggle("on", b.dataset.bg === theme.bg);
  $("bg-own").classList.toggle("on", theme.bg === "bild");
}

function localTheme() {
  try { return JSON.parse(store.get(THEME_KEY)) || null; } catch (e) { return null; }
}

function saveLocal(t) {
  if (!store.set(THEME_KEY, JSON.stringify(t))) {  // picture too big for this browser's storage: keep the rest
    store.set(THEME_KEY, JSON.stringify({ ...t, bg: t.bg === "bild" ? "wiese" : t.bg, image: "", hash: "" }));
  }
}

function pushTheme(withImage) {
  const msg = { type: "theme", color: theme.color, bg: theme.bg, hash: theme.hash, text: theme.text };
  if (withImage && theme.bg === "bild") msg.image = theme.image;
  send(msg);
}

function setTheme(changes) {
  applyTheme({ ...theme, ...changes });
  saveLocal(theme);
  pushTheme(!!changes.image);
}

async function sha256Hex(text) {
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
  return Array.from(hash, (b) => b.toString(16).padStart(2, "0")).join("");
}

// From the server: the room's stored look. The therapist's own saved look wins (and is sent up once).
function onTheme(msg) {
  const server = msg.color ? { color: msg.color, bg: msg.bg, image: msg.image || "", hash: msg.hash || "", text: msg.text || "" } : null;
  if (myRole === "t") {
    const mine = localTheme();
    if (mine && !themePushed && role === "t") {
      themePushed = true;
      applyTheme(mine);
      if (!server || server.color !== mine.color || server.bg !== mine.bg || server.text !== (mine.text || "") || (mine.bg === "bild" && server.hash !== mine.hash)) pushTheme(false);
      return;
    }
    if (server && !mine) saveLocal(server);
  }
  if (server) applyTheme(server);
}

if (myRole === "t") {
  $("bg").hidden = false;
  if (localTheme()) applyTheme(localTheme());
}
$("bg").addEventListener("click", () => {
  $("theme").hidden = !$("theme").hidden;
  $("bg").classList.toggle("on", !$("theme").hidden);
});
for (const b of document.querySelectorAll("#theme [data-bg]")) {
  b.addEventListener("click", () => setTheme({ bg: b.dataset.bg, image: "", hash: "" }));
}
$("color").addEventListener("change", () => setTheme({ color: $("color").value.toLowerCase() }));
$("text").addEventListener("change", () => setTheme({ text: $("text").value.trim().slice(0, 300) }));
$("color-reset").addEventListener("click", () => setTheme({ color: DEFAULT_THEME.color }));
$("bg-own").addEventListener("click", () => $("bg-file").click());
$("bg-file").addEventListener("change", async () => {
  const file = $("bg-file").files[0];
  $("bg-file").value = "";
  if (!file) return;
  try {
    // shrunk and re-drawn here, so only plain pixels leave the browser (no photo metadata)
    const bitmap = await createImageBitmap(file);
    const scale = Math.min(1, 1600 / Math.max(bitmap.width, bitmap.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(bitmap.width * scale);
    canvas.height = Math.round(bitmap.height * scale);
    canvas.getContext("2d").drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    let image = canvas.toDataURL("image/jpeg", 0.75);
    if (image.length > 900000) image = canvas.toDataURL("image/jpeg", 0.5);
    if (image.length > 900000) throw new Error("too big");
    const hash = await sha256Hex(image.split(",", 2)[1]);
    setTheme({ bg: "bild", image, hash });
    $("theme-hint").textContent = "Gilt auch für Ihre Klient:in: gespeichert und schon im Warteraum zu sehen.";
  } catch (e) {
    $("theme-hint").textContent = "Dieses Bild ging leider nicht. Bitte ein anderes (JPEG oder PNG) wählen.";
  }
});

// The therapist's welcome text: shown to the client while the therapist is not (yet) in the call.
function showWelcome() {
  const connected = !!$("remote").srcObject;
  $("welcome").textContent = theme.text;
  $("welcome").hidden = myRole !== "c" || !theme.text || connected || left;  // not after hanging up
}

// Waiting page: fetch the room's look right away, without taking a seat.
function peek() {
  if (!validLink) return;
  const probe = new WebSocket(`wss://${location.host}/ws`);
  probe.onopen = () => probe.send(JSON.stringify({ token, peek: true }));
  probe.onmessage = (e) => {
    const msg = JSON.parse(e.data);
    if (msg.type === "theme" && !(myRole === "t" && localTheme())) onTheme(msg);
    probe.close();
  };
}
peek();

// ---------------------------------------------------------------- joining and controls
$("join").addEventListener("click", async () => {
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true },
      video: { width: { ideal: 1280 }, height: { ideal: 720 } } });
  } catch (e) {
    say("Kein Zugriff auf Kamera oder Mikrofon. Bitte im Browser erlauben und die Seite neu laden.");
    return;
  }
  $("local").srcObject = stream;
  $("tile-local").dataset.on = "";
  layout();
  $("join").hidden = true;
  $("bar").hidden = false;
  $("share").hidden = !canShare;
  left = false;
  showWelcome();
  connect();
});

function label(button, text) { button.title = text; button.setAttribute("aria-label", text); }

function toggle(kind, button, offText, onText) {
  const track = stream && stream.getTracks().find((t) => t.kind === kind);
  if (!track) return;
  track.enabled = !track.enabled;
  label(button, track.enabled ? offText : onText);
  button.classList.toggle("off", !track.enabled);
}
$("mic").addEventListener("click", (e) => toggle("audio", e.currentTarget, "Mikrofon aus", "Mikrofon ein"));
$("cam").addEventListener("click", (e) => toggle("video", e.currentTarget, "Kamera aus", "Kamera ein"));

// Screen sharing: the screen replaces the camera picture for the other side until sharing stops.
// The browser's own picker is the only prompt; nothing is captured before the user picks something there.
const outVideo = () => screenTrack || (stream && stream.getVideoTracks()[0]) || null;

async function showVideo() {
  if (videoSender) await videoSender.replaceTrack(outVideo()).catch(() => {});
  const sharing = !!screenTrack;
  $("local").srcObject = sharing ? new MediaStream([screenTrack]) : stream;
  $("local").classList.toggle("screen", sharing);
  $("tile-local").classList.toggle("screen", sharing);
  $("sharing").hidden = !sharing;
  label($("share"), sharing ? "Teilen beenden" : "Bildschirm teilen");
  $("share").classList.toggle("on", sharing);
  $("cam").disabled = sharing;
}

async function startShare() {
  let display;
  try {
    display = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
  } catch (e) {
    return;  // picker cancelled or refused: nothing changes
  }
  const track = display.getVideoTracks()[0];
  if (!stream || left || screenTrack || !track) { display.getTracks().forEach((t) => t.stop()); return; }
  screenTrack = track;
  if ("contentHint" in track) track.contentHint = "detail";
  track.addEventListener("ended", stopShare);  // "Stop sharing" in the browser's own bar
  await showVideo();
}

async function stopShare() {
  if (!screenTrack) return;
  const track = screenTrack;
  screenTrack = null;
  track.removeEventListener("ended", stopShare);
  track.stop();
  await showVideo();
}
$("share").addEventListener("click", () => (screenTrack ? stopShare() : startShare()));

// Layout: which picture is big, and which are hidden. Hiding the big one makes the other one big; hidden
// pictures come back via the chips at the bottom left. Purely local: the other side sees no change.
const view = { main: "remote", hidden: { remote: false, local: false } };
const other = (who) => (who === "remote" ? "local" : "remote");
function layout() {
  const localOn = "on" in $("tile-local").dataset;
  const shown = (who) => !view.hidden[who] && (who === "remote" || localOn);
  const big = shown(view.main) ? view.main : other(view.main);
  for (const who of ["remote", "local"]) {
    const tile = $("tile-" + who);
    tile.classList.toggle("gone", view.hidden[who]);
    tile.classList.toggle("big", who === big);
    tile.classList.toggle("small", who !== big);
    $("chip-" + who).hidden = !view.hidden[who] || (who === "local" && !localOn);
  }
  placeTools();
}

// The big video is letterboxed (object-fit: contain): put its buttons into the picture's own top right
// corner, not the corner of the window.
function placeTools() {
  for (const who of ["remote", "local"]) {
    const tile = $("tile-" + who), video = $(who), tools = tile.querySelector(".tools");
    let top = 8, right = 8;
    if (tile.classList.contains("big") && video.videoWidth && video.videoHeight) {
      const w = tile.clientWidth, h = tile.clientHeight;
      const scale = Math.min(w / video.videoWidth, h / video.videoHeight);
      top += Math.max(0, (h - video.videoHeight * scale) / 2);
      right += Math.max(0, (w - video.videoWidth * scale) / 2);
    }
    tools.style.top = top + "px";
    tools.style.right = right + "px";
  }
}
window.addEventListener("resize", placeTools);
for (const id of ["remote", "local"]) {
  $(id).addEventListener("loadedmetadata", placeTools);
  $(id).addEventListener("resize", placeTools);  // the other side turned the phone or started sharing
}
for (const who of ["remote", "local"]) {
  $("tile-" + who).querySelector(".tools").addEventListener("click", (e) => {
    const button = e.target.closest("button");
    const act = button && button.dataset.act;
    if (act === "main") { view.main = who; view.hidden[who] = false; }
    if (act === "min") { view.hidden[who] = true; if (view.main === who) view.main = other(who); }
    layout();
  });
  $("chip-" + who).addEventListener("click", () => { view.hidden[who] = false; layout(); });
}
layout();

// Full screen for the whole page; not offered where the browser can't (e.g. iPhone).
if (document.fullscreenEnabled && document.documentElement.requestFullscreen) {
  $("full").hidden = false;
  $("full").addEventListener("click", () => (document.fullscreenElement
    ? document.exitFullscreen() : document.documentElement.requestFullscreen()).catch(() => {}));
  document.addEventListener("fullscreenchange", () => {
    label($("full"), document.fullscreenElement ? "Vollbild beenden" : "Vollbild");
    $("full").classList.toggle("on", !!document.fullscreenElement);
  });
}

$("kick").addEventListener("click", () => {
  if (confirm("Die andere Person aus der Sitzung entfernen? Sie kann mit diesem Gerät nicht wieder beitreten.")) send({ type: "kick" });
});

// Waiting room: the client gets in only when the therapist lets it in.
function knock(on) {
  $("admit").hidden = !on;
  document.title = on ? "● Klient:in wartet · easyPrax" : TITLE;
  if (on) {
    say("");
    chime();
  }
}
function chime() {  // short soft tone, so a therapist in another tab notices
  try {
    const ctx = new AudioContext(), osc = ctx.createOscillator(), gain = ctx.createGain();
    osc.frequency.value = 660;
    gain.gain.setValueAtTime(0.0001, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.2, ctx.currentTime + 0.05);
    gain.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + 0.8);
    osc.connect(gain).connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.85);
    osc.onended = () => ctx.close();
  } catch (e) { /* no sound: the box and the tab title still show it */ }
}
$("admit-yes").addEventListener("click", () => { knock(false); send({ type: "admit" }); });
$("admit-no").addEventListener("click", () => {
  if (confirm("Die wartende Person ablehnen? Sie kann mit diesem Gerät nicht wieder beitreten.")) { knock(false); send({ type: "kick" }); }
});

$("leave").addEventListener("click", () => {
  left = true;
  knock(false);
  send({ type: "bye" });
  closePeer();
  stopShare();
  if (ws) ws.close();
  if (stream) stream.getTracks().forEach((t) => t.stop());
  stream = null;
  $("local").srcObject = null;
  delete $("tile-local").dataset.on;
  layout();
  $("bar").hidden = true;
  $("theme").hidden = true;
  $("bg").classList.remove("on");
  for (const [id, text] of [["mic", "Mikrofon aus"], ["cam", "Kamera aus"]]) { label($(id), text); $(id).classList.remove("off"); }
  $("join").hidden = false;
  $("join").textContent = "Wieder beitreten";
  say("Sitzung verlassen.");
  showWelcome();
});

// ---------------------------------------------------------------- signalling
function connect() {
  say("Verbinde …");
  themePushed = false;
  ws = new WebSocket(`wss://${location.host}/ws`);
  ws.onopen = () => { retry = 0; send({ token, seat: seatKey }); };
  ws.onmessage = (e) => onSignal(JSON.parse(e.data));
  ws.onclose = () => {
    if (left) return;
    knock(false);
    closePeer();
    say("Verbindung unterbrochen, neuer Versuch …");
    setTimeout(connect, Math.min(1000 * 2 ** retry++, 15000));
  };
}

async function onSignal(msg) {
  switch (msg.type) {
    case "welcome": role = msg.role; iceServers = msg.iceServers; break;
    case "theme": onTheme(msg); break;
    case "theme-need-image": pushTheme(true); break;
    case "waiting": say(waitText()); break;
    case "lobby": say("Ihre Therapeut:in ist da und lässt Sie gleich herein …"); break;
    case "knock": knock(true); break;
    case "ready":
      knock(false);
      newPeer();  // (clears the peer state first, the remove button included)
      $("kick").hidden = role !== "t";
      if (role === "t") await offer();
      break;
    case "offer":
      if (!pc) newPeer();
      await pc.setRemoteDescription(msg.sdp);
      await flushIce();
      await pc.setLocalDescription(await pc.createAnswer());
      send({ type: "answer", sdp: pc.localDescription });
      await showCode();
      break;
    case "answer":
      if (pc) { await pc.setRemoteDescription(msg.sdp); await flushIce(); await showCode(); }
      break;
    case "ice":
      if (pc && pc.remoteDescription) await pc.addIceCandidate(msg.candidate).catch(() => {});
      else pending.push(msg.candidate);
      break;
    case "bye":
    case "peer-left":
      knock(false);
      closePeer();
      say(waitText());
      break;
    case "kicked":
      knock(false);
      closePeer();
      say("Die Person wurde entfernt und kann mit diesem Gerät nicht wieder beitreten. Kommt sie trotzdem wieder: in easyPrax einen neuen Videolink erstellen und Ihrer Klient:in schicken.");
      break;
    case "error":
      if (msg.reason === "occupied") {  // the seat is taken; it frees up if the other connection was just a dead one
        closePeer();
        say("Mit diesem Link ist gerade schon jemand in der Sitzung. Neuer Versuch in 15 Sekunden …");
        ws.onclose = null;
        ws.close();
        setTimeout(() => { if (!left) connect(); }, 15000);
        break;
      }
      left = true;
      closePeer();
      stopShare();
      say(msg.reason === "replaced" ? "Die Sitzung wurde in einem anderen Fenster geöffnet."
        : msg.reason === "removed" ? "Sie wurden aus der Sitzung entfernt."
        : msg.reason === "busy" || msg.reason === "rate" ? "Der Dienst ist gerade überlastet. Bitte die Seite später neu laden."
        : "Dieser Link ist ungültig oder abgelaufen. Bitte um einen neuen Link bitten.");
      break;
  }
}

function newPeer() {
  closePeer();
  pc = new RTCPeerConnection({ iceServers });
  stream.getAudioTracks().forEach((t) => pc.addTrack(t, stream));
  const video = outVideo();  // the shared screen, when sharing runs while the other side (re)joins
  videoSender = video ? pc.addTrack(video, stream) : null;
  pc.onicecandidate = (e) => { if (e.candidate) send({ type: "ice", candidate: e.candidate }); };
  pc.ontrack = (e) => { $("remote").srcObject = e.streams[0]; say(""); showWelcome(); };
  pc.oniceconnectionstatechange = () => {
    const s = pc && pc.iceConnectionState;
    if (s === "disconnected") say("Verbindung schwach …");
    if (s === "connected" || s === "completed") say("");
    if (s === "failed" && role === "t") offer(true);
  };
}

async function offer(iceRestart = false) {
  await pc.setLocalDescription(await pc.createOffer({ iceRestart }));
  send({ type: "offer", sdp: pc.localDescription });
}

async function flushIce() {
  for (const c of pending.splice(0)) await pc.addIceCandidate(c).catch(() => {});
}

function closePeer() {
  if (pc) { pc.close(); pc = null; }
  $("kick").hidden = true;
  videoSender = null;
  pending = [];
  $("remote").srcObject = null;
  showWelcome();
  $("verify").hidden = true;
  $("code").hidden = true;
}

// Safety code: both browsers derive it from the two DTLS key fingerprints of this call. The media keys are
// bound to these fingerprints, so if both sides read the same code, nobody changed the handshake on the way
// (signalling server, relay). Different codes = someone swapped a fingerprint. Limit: this page itself comes
// from the meet server; a server that hands out a changed page could also show a made-up code.
const fingerprints = (desc) => [...new Set(((desc && desc.sdp) || "").split(/\r?\n/)
  .filter((line) => /^a=fingerprint:/i.test(line)).map((line) => line.slice(14).trim().toUpperCase()))].sort().join(",");

async function showCode() {
  const conn = pc;
  if (!conn || !window.crypto || !crypto.subtle) return;
  const sides = [fingerprints(conn.localDescription), fingerprints(conn.remoteDescription)];
  if (!sides[0] || !sides[1]) return;
  const data = new TextEncoder().encode("easyprax-meet-code-v1|" + sides.sort().join("|"));
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", data));
  if (conn !== pc) return;
  let n = 0n;
  for (const byte of hash.slice(0, 6)) n = (n << 8n) | BigInt(byte);
  const digits = (n % 1000000000000n).toString().padStart(12, "0");
  $("code-value").textContent = digits.replace(/(\d{3})(?=\d)/g, "$1 ");
  $("verify").hidden = false;
}
$("verify").addEventListener("click", () => {
  $("code").hidden = !$("code").hidden;
  $("verify").classList.toggle("on", !$("code").hidden);
});
