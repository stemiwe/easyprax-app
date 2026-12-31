// Smoke test of the UI against the REAL Rust core (no mock): builds the UI with VITE_CORE_BRIDGE into dist-core/,
// starts a sync server and three `easyprax-bridge` processes (= three devices) with fresh data dirs, and walks
// through setup, records, invoices, sync, pairing a second device and recovery on a third in headless Chrome.
// Needs the debug binaries (cargo build -p easyprax-bridge, and the sync server) and Chrome or Chromium.
// Run: npm run smoke:core        (CHROME=/path, SMOKE_OUT=<screenshot dir>, SMOKE_RUNS=<data dir> override)
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { createServer as createTcp } from "node:net";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateSync } from "node:zlib";
import { chromium } from "playwright-core";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(root, "dist-core");
const bin = resolve(root, "../target/debug");
const out = process.env.SMOKE_OUT ?? resolve(root, "../../../tmp/easyprax/ui-core");
const run = join(process.env.SMOKE_RUNS ?? resolve(root, "../../../tmp/easyprax/smoke-core"), new Date().toISOString().replace(/[:.]/g, "-"));
const chrome = process.env.CHROME ?? ["/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"].find(existsSync);
const BASE = "/some/sub/path/";
const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2" };
const PASS_A = "korrekt pferd batterie 9", PASS_B = "zweites geraet mit eigener 7", PASS_C = "drittes geraet nach verlust 5";

// always test the current code: the bridge is no default workspace member, so name both packages
console.log("· building easyprax-bridge and easyprax-sync");
const cargo = spawnSync("cargo", ["build", "-p", "easyprax-bridge", "-p", "easyprax-sync", "--manifest-path", resolve(root, "../Cargo.toml")], { stdio: ["ignore", "inherit", "inherit"] });
if (cargo.status !== 0) throw new Error("cargo build failed");
const token = randomBytes(24).toString("hex"); // the bridges only answer calls that carry it
if (!chrome) throw new Error("no Chrome/Chromium found (set CHROME=/path/to/browser)");

const freePort = () => new Promise((ok, no) => { const s = createTcp().once("error", no).listen(0, "127.0.0.1", () => { const { port } = s.address(); s.close(() => ok(port)); }); });
const [pSync, pA, pB, pC] = [await freePort(), await freePort(), await freePort(), await freePort()];
const syncUrl = `http://127.0.0.1:${pSync}`;

// ---- build (never into dist/) ----
console.log("· building the UI for the bridge");
const built = spawnSync(process.execPath, [join(root, "node_modules/vite/bin/vite.js"), "build", "--outDir", "dist-core", "--logLevel", "warn"],
  { cwd: root, env: { ...process.env, VITE_CORE_BRIDGE: `http://127.0.0.1:${pA}`, VITE_CORE_BRIDGE_TOKEN: token, VITE_CORE_BRIDGE_EXPORT_DIR: join(run, "export"), VITE_SYNC_SERVER: syncUrl }, stdio: "inherit" });
if (built.status !== 0) throw new Error("vite build failed");

// ---- processes ----
mkdirSync(out, { recursive: true });
for (const f of readdirSync(out)) if (f.endsWith(".png")) rmSync(join(out, f));
for (const d of ["sync", "a", "b", "c", "export"]) mkdirSync(join(run, d), { recursive: true });
const children = [];
const start = (name, cmd, args, env = {}) => {
  const child = spawn(cmd, args, { env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  child.stdout.on("data", (d) => (log += d));
  child.stderr.on("data", (d) => (log += d));
  child.on("exit", (code) => { writeFileSync(join(run, `${name}.log`), log); if (code && !stopping) problems.push(`${name} exited with code ${code}: ${log.slice(-400)}`); });
  children.push(child);
};
let stopping = false;
const problems = [];
const coreErrors = []; // every error the core answered, for the report
start("sync", join(bin, "easyprax-sync"), [], { EASYPRAX_SYNC_LISTEN: `127.0.0.1:${pSync}`, EASYPRAX_SYNC_DATA: join(run, "sync"), EASYPRAX_SYNC_ACCESS_CODES: "1" });
for (const [d, p] of [["a", pA], ["b", pB], ["c", pC]]) start(`bridge-${d}`, join(bin, "easyprax-bridge"), [join(run, d), String(p)], { EASYPRAX_BRIDGE_TOKEN: token });

const coreCall = async (port, cmd, args = {}) => (await fetch(`http://127.0.0.1:${port}/core`, { method: "POST", headers: { "X-Bridge-Token": token }, body: JSON.stringify({ cmd, args }) })).json();
const until = async (what, fn, ms = 30000) => {
  const end = Date.now() + ms;
  for (;;) {
    try { const v = await fn(); if (v) return v; } catch { /* not yet */ }
    if (Date.now() > end) throw new Error(`timeout: ${what}`);
    await new Promise((r) => setTimeout(r, 250));
  }
};
for (const p of [pA, pB, pC]) await until(`bridge on ${p}`, async () => (await coreCall(p, "app_state")).ok?.stage === "new");
if ((await (await fetch(`http://127.0.0.1:${pA}/core`, { method: "POST", body: JSON.stringify({ cmd: "app_state", args: {} }) })).json()).err?.code !== "forbidden") throw new Error("the bridge answers without its token");
await until("sync server", async () => (await fetch(`${syncUrl}/v1/health`)).ok);
// a new practice needs a one-time access code on this server (as on sync.easyprax.at)
const newCode = spawnSync(join(bin, "easyprax-sync"), ["new-code"], { env: { ...process.env, EASYPRAX_SYNC_DATA: join(run, "sync") }, encoding: "utf8" });
if (newCode.status !== 0) throw new Error(`new-code failed: ${newCode.stderr}`);
const accessCode = newCode.stdout.trim();
if (!/^([0-9A-HJKMNP-TV-Z]{4}-){3}[0-9A-HJKMNP-TV-Z]{4}$/.test(accessCode)) throw new Error(`odd access code: ${accessCode}`);

// ---- static server with the app's CSP (plus the bridges in connect-src) ----
const csp = JSON.parse(readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8")).app.security.csp
  .replace(/connect-src ([^;]*)/, `connect-src $1 ${[pA, pB, pC].map((p) => `http://127.0.0.1:${p}`).join(" ")}`);
const server = createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  const file = path.startsWith(BASE) ? normalize(join(dist, path.slice(BASE.length) || "index.html")) : "";
  if (!file.startsWith(dist) || !existsSync(file)) { res.writeHead(404).end(); return; }
  res.writeHead(200, { "Content-Type": TYPES[extname(file)] ?? "application/octet-stream", "Content-Security-Policy": csp }).end(readFileSync(file));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const origin = `http://127.0.0.1:${server.address().port}`;

// ---- browser ----
const browser = await chromium.launch({ executablePath: chrome, headless: true });
const expected = new Set(); // error codes of the core that the current step provokes on purpose
async function device(name, port) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: "de-AT" });
  // no guided tour in the scripts (it would cover the pages they click through)
  await context.addInitScript(() => { try { localStorage.setItem("easyprax.tour", "off"); localStorage.setItem("easyprax.terms", JSON.stringify({ version: "9999-12-31", at: new Date().toISOString() })); } catch { /* opaque origin */ } });
  const page = await context.newPage();
  const base = `${origin}${BASE}${port === pA ? "" : `?bridge=${port}`}`;
  page.on("console", (m) => { if (m.type() === "error" || /Content Security Policy/i.test(m.text())) problems.push(`${name} console: ${m.text()}`); });
  page.on("pageerror", (e) => problems.push(`${name} pageerror: ${e.message}`));
  // a reload may cut off a poll that is on its way to the bridge: that is no failure
  page.on("requestfailed", (r) => { if (!(r.url().endsWith("/core") && r.failure()?.errorText === "net::ERR_ABORTED")) problems.push(`${name} request failed: ${r.url()} ${r.failure()?.errorText}`); });
  page.on("request", (r) => { if (!r.url().startsWith(origin) && !r.url().startsWith(`http://127.0.0.1:${port}/core`) && !/^(data|blob):/.test(r.url())) problems.push(`${name} request outside the app: ${r.url()}`); });
  page.on("response", async (r) => {
    if (!r.url().endsWith("/core")) return;
    try {
      const answer = await r.json();
      if (!answer.err) return;
      const sent = JSON.parse(r.request().postData() ?? "{}");
      const args = JSON.stringify(sent.args ?? {}).replace(/"(passphrase|old|new|recovery_key|code)":"[^"]*"/g, '"$1":"…"').slice(0, 300);
      const ok = expected.has(answer.err.code);
      coreErrors.push(`${ok ? "expected" : "UNEXPECTED"} ${name} ${sent.cmd} ${args} -> ${answer.err.code}: ${answer.err.message}`);
      if (!ok) problems.push(`${name} core error: ${sent.cmd} ${args} -> ${answer.err.code}: ${answer.err.message}`);
    } catch { /* page closed */ }
  });
  const text = (t) => page.getByText(t, { exact: false }).first();
  const go = (hash) => page.goto(`${base}#${hash}`);
  const button = (n) => page.getByRole("button", { name: n, exact: typeof n === "string" });
  /** "Jetzt synchronisieren" and wait until nothing is pending. */
  const sync = async () => {
    await go("/einstellungen/geraete");
    await button("Jetzt synchronisieren").click();
    await page.waitForFunction(() => /verbunden, alles übertragen/.test(document.querySelector("main")?.textContent ?? "") && /Ausstehende Änderungen\s*0/.test(document.querySelector("main dl")?.textContent ?? ""), null, { timeout: 30000 });
  };
  /** True when the first PDF canvas shows real content (not an empty white page). */
  const pdfDrawn = async (scope = "") => {
    await page.locator(`${scope} .pdf canvas`).first().waitFor();
    return until(`${name}: PDF drawn`, () => page.evaluate((sel) => {
      const c = document.querySelector(`${sel} .pdf canvas`);
      if (!c || !c.width) return false;
      const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data;
      let dark = 0;
      for (let i = 0; i < d.length; i += 4 * 7) if (d[i + 3] > 0 && d[i] + d[i + 1] + d[i + 2] < 380) dark++;
      return dark > 200;
    }, scope), 20000);
  };
  return { name, page, base, text, go, button, sync, pdfDrawn };
}
let n = 0;
const shot = async (d, name) => { await d.page.waitForTimeout(300); await d.page.screenshot({ path: join(out, `${String(++n).padStart(2, "0")}-${name}.png`), fullPage: true }); };
const step = (msg) => console.log(`· ${msg}`);
const expecting = async (code, fn) => { expected.add(code); try { await fn(); } finally { expected.delete(code); } };

/** A small PNG (the practice logo): blue rectangle with a lighter bar (a made-up practice colour). */
function png(w, h) {
  const crcTable = Array.from({ length: 256 }, (_, i) => { let c = i; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
  const crc = (buf) => { let c = 0xffffffff; for (const b of buf) c = crcTable[(c ^ b) & 255] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
  const chunk = (type, data) => { const len = Buffer.alloc(4); len.writeUInt32BE(data.length); const body = Buffer.concat([Buffer.from(type), data]); const sum = Buffer.alloc(4); sum.writeUInt32BE(crc(body)); return Buffer.concat([len, body, sum]); };
  const head = Buffer.alloc(13); head.writeUInt32BE(w, 0); head.writeUInt32BE(h, 4); head[8] = 8; head[9] = 2;
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const o = y * (w * 3 + 1) + 1 + x * 3; const bar = y > h * 0.4 && y < h * 0.6; raw[o] = bar ? 0x9c : 0x2f; raw[o + 1] = bar ? 0xc3 : 0x5d; raw[o + 2] = bar ? 0xe5 : 0x8a; }
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", head), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}
const logoFile = join(run, "logo.png");
writeFileSync(logoFile, png(240, 80));

let A, B, C;
try {
  A = await device("A", pA);
  const a = A.page;

  // ---- A: setup with recovery sheet ----
  await A.go("/");
  await A.text("Willkommen").waitFor();
  await A.button(/Neue Praxis einrichten/).click();
  await a.fill("#su-name", "Praxis Sonnenhof");
  await a.fill("#su-device", "Laptop A");
  await a.fill("#su-pp-1", "kurz");
  await A.text("Noch 8 Zeichen").waitFor();
  await a.fill("#su-pp-1", PASS_A);
  await a.fill("#su-pp-2", PASS_A);
  await a.fill("#su-code", accessCode.toLowerCase().replaceAll("-", " ")); // kept over the reload below
  await A.button("Weiter").click();
  await a.locator(".keyshow li b").first().waitFor({ timeout: 30000 });
  const groups = await a.locator(".keyshow li b").allTextContents();
  if (groups.length !== 14) throw new Error(`expected 14 groups, got ${groups.length}`);
  // an interrupted setup (page reloaded) continues at the same key
  await a.reload();
  await a.locator(".keyshow li b").first().waitFor();
  if ((await a.locator(".keyshow li b").allTextContents()).join("-") !== groups.join("-")) throw new Error("setup_info shows another key after the reload");
  step("A: setup begun, resumed after a reload with the same key");
  await A.button("Wiederherstellungsblatt drucken").click();
  await A.pdfDrawn("dialog[open]");
  await shot(A, "a-recovery-sheet");
  await A.button("Schließen").click();
  await a.getByLabel("Das Blatt ist gedruckt").check();
  await A.button("Weiter").click();
  const labels = await a.locator(".keygroups label").all();
  for (const label of labels) await label.locator("input").fill("0000");
  await expecting("recovery_mismatch", async () => {
    await A.button("Einrichtung abschließen").click();
    await A.text("stimmt nicht mit dem Wiederherstellungsblatt überein").waitFor();
  });
  for (const label of labels) await label.locator("input").fill(groups[Number((await label.textContent()).replace(/\D/g, "")) - 1].toLowerCase());
  await A.button("Einrichtung abschließen").click();
  await a.locator("nav.main").waitFor({ timeout: 30000 });
  await a.getByRole("heading", { name: "Dashboard", exact: true }).waitFor();
  step("A: setup confirmed, unlocked");
  await shot(A, "a-dashboard-new");
  if (await A.button("Verstanden").count()) { await A.button("Verstanden").click(); await A.button("Verstanden").waitFor({ state: "detached" }); }

  // ---- A: practice settings with logo ----
  await A.go("/einstellungen/praxis");
  await a.fill("#p-head", "Praxis Sonnenhof\nMag.a Maria Muster\nPsychotherapeutin (Systemische Familientherapie)\nMusterstraße 1/2, 1020 Wien\npraxis@example.at");
  await a.fill("#p-reg", "Eingetragen in die Psychotherapeut:innenliste des Bundesministeriums");
  await a.fill("#p-method", "Systemische Familientherapie");
  await a.locator("form").first().getByRole("button", { name: "Speichern" }).click();
  await A.text("Einstellungen gespeichert").waitFor();
  await a.setInputFiles("#p-logo", logoFile);
  await A.text("Logo gespeichert").waitFor();
  await a.locator("img.thumb").waitFor();
  await a.reload();
  await a.locator("img.thumb").waitFor();
  if ((await a.locator("#p-head").innerText()).split("\n").length < 5) throw new Error("letterhead lines were not stored");
  // bank details moved to Einstellungen → Rechnungen (2026-12-14)
  await A.go("/einstellungen/rechnungen");
  await a.fill("#p-holder", "Maria Muster");
  await a.fill("#p-iban", "AT00 0000 0000 0000 0000");
  await a.fill("#p-bic", "XXXXATWW");
  await a.fill("#c-fee", "95,5"); // the standard fee sits in Einstellungen → Rechnungen since 0.3
  await a.locator("form").first().getByRole("button", { name: "Speichern" }).click();
  await A.text("Rechnungseinstellungen gespeichert").waitFor();
  await a.reload();
  await a.locator("#p-iban").waitFor();
  if ((await a.inputValue("#p-iban")) !== "AT00 0000 0000 0000 0000") throw new Error("bank details were not stored");
  if ((await a.inputValue("#c-fee")) !== "95,50") throw new Error("default fee was not stored");
  await A.go("/einstellungen/praxis");
  step("A: practice settings and logo stored");
  await shot(A, "a-settings-practice");

  // ---- A: client, session, invoice from the session ----
  await A.go("/klienten/neu");
  await a.fill("#c-first", "Vera");
  await a.fill("#c-last", "Versuch");
  await a.selectOption("#c-gender", "F");
  await a.fill("#c-email", "vera.versuch@example.at");
  await a.fill("#c-street", "Beispielgasse 3/7");
  await a.fill("#c-zip", "1070");
  await a.fill("#c-city", "Wien");
  await a.fill("#c-svnr", "1234 050390");
  await a.fill("#c-icd", "F32");
  await a.locator(".icd-list li").first().waitFor({ timeout: 20000 });
  await a.locator(".icd-list li").first().dispatchEvent("pointerdown");
  await A.button("Speichern").click();
  await a.getByRole("heading", { name: "Vera Versuch" }).waitFor();
  await A.text("Sehr geehrte Frau Versuch").waitFor();
  if (!(await a.locator("dl").nth(1).textContent()).includes("95,50 €")) throw new Error("the default fee is not shown as 95,50 €");
  await shot(A, "a-client");
  const clientPath = new URL(a.url()).hash.slice(1);
  await a.getByRole("link", { name: "Neue Sitzung" }).click();
  await a.selectOption("#s-kind", { index: 1 }); // the kind is required (2026-12-08)
  await a.locator(".rt-area").nth(0).fill("Erstes Gespräch: Anliegen und Rahmen (Smoke-Test, erfunden).");
  await a.locator(".rt-area").nth(1).fill("Ruhiger Verlauf.\nZweite Zeile.");
  if ((await a.locator(".rt-area").count()) !== 4) throw new Error("a new practice should have four session fields");
  await A.button("Speichern").click();
  await A.button("Rechnung erstellen").waitFor();
  await A.text("Zweite Zeile.").waitFor();
  await shot(A, "a-session");
  await A.button("Rechnung erstellen").click();
  await A.pdfDrawn();
  await A.text("Entwurf").waitFor();
  step("A: client, session, invoice draft; the real PDF renders in the preview");
  await shot(A, "a-invoice-draft");
  const invoice1 = new URL(a.url()).hash.slice(1);
  await A.button("Ohne E-Mail abschließen").click();
  await A.button("Abschließen").click();
  // closing/finalizing a draft returns to the invoice overview; reopen the finalized invoice to verify number + export
  await a.getByRole("heading", { name: "Rechnungen" }).waitFor();
  await A.go(invoice1);
  await a.getByRole("heading", { name: "Abgeschlossen" }).waitFor();
  const number1 = Number((await a.locator("h1").textContent()).replace(/\D/g, ""));
  if (!/^\d{7}$/.test(String(number1))) throw new Error(`no invoice number after finalising: ${number1}`);
  if (await a.getByRole("link", { name: "Bearbeiten" }).count()) throw new Error("a final invoice still offers Bearbeiten");
  await A.pdfDrawn();
  await A.button("Als bezahlt markieren").click();
  await A.button("Zurück auf offen").click();
  await A.button("Als bezahlt markieren").waitFor();
  for (const [choice, file] of [["unverschlüsselt", `${number1}.pdf`], ["verschlüsselt", `verschluesselt-${number1}.pdf`]]) {
    await A.button("PDF speichern unter …").click();
    await a.locator("dialog[open]").getByLabel(choice, { exact: false }).first().check();
    await a.locator("dialog[open]").getByRole("button", { name: "Speichern", exact: true }).click();
    await A.text("PDF gespeichert").waitFor();
    const saved = readFileSync(join(run, "export", file));
    if (saved.subarray(0, 5).toString() !== "%PDF-" || saved.includes("/Encrypt") !== (choice === "verschlüsselt")) throw new Error(`export ${file}: not the expected PDF`);
    await a.locator(".toasts button").first().click();
    await a.locator(".toasts > div").first().waitFor({ state: "detached", timeout: 15000 });
  }
  step(`A: invoice ${number1} final and locked; paid and back to open; exported plain and encrypted`);
  await shot(A, "a-invoice-final");

  // ---- A: second invoice, sending without SMTP stays a draft ----
  await A.go(`/rechnungen/neu?klient=${clientPath.split("/").pop()}`);
  await a.waitForFunction(() => document.querySelector("#i-amount")?.value === "95,50");
  await A.button("Speichern").click();
  await A.button("Direkt senden").waitFor();
  const invoice2 = new URL(a.url()).hash.slice(1);
  await expecting("smtp_not_configured", async () => {
    await A.button("Direkt senden").click();
    await a.locator("dialog[open] #mail-body").waitFor();
    await shot(A, "a-send-preview");
    await A.button("Jetzt verschicken").click();
    await A.text("E-Mail-Versand ist noch nicht eingerichtet").waitFor();
  });
  await A.button("Ohne E-Mail abschließen").waitFor();
  step("A: sending without SMTP shows the core's message, the invoice stays a draft");
  await shot(A, "a-send-error");

  // ---- A: session fields and mail template ----
  await A.go("/sitzungen/einstellungen");
  await a.locator("table.fieldset tbody tr").nth(3).waitFor();
  await a.fill("#o-new", "Träume");
  await A.button("Hinzufügen").click();
  await a.locator("table.fieldset tbody tr").nth(4).waitFor();
  await a.locator("table.fieldset tbody tr").nth(0).locator('input[type="text"]').fill("Thema");
  await a.locator("table.fieldset tbody tr").nth(4).getByRole("button", { name: "nach oben" }).click();
  // dismiss any existing toast before saving (toasts persist until dismissed, replaced, or navigation)
  if (await a.locator(".toasts button").count()) await a.locator(".toasts button").first().click();
  await a.locator(".toasts > div").first().waitFor({ state: "detached", timeout: 15000 });
  await A.button("Speichern").click();
  await a.getByText("Gespeichert.", { exact: true }).waitFor();
  await a.reload();
  await a.locator("table.fieldset tbody tr").nth(4).waitFor();
  const fieldOrder = await a.locator('table.fieldset tbody tr input[type="text"]').evaluateAll((els) => els.map((e) => e.value));
  if (fieldOrder.join("|") !== "Thema|Verlauf|Interventionen|Träume|Vereinbarungen / nächste Schritte") throw new Error(`session fields: ${fieldOrder.join("|")}`);
  await shot(A, "a-session-fields");
  await A.go("/rechnungen/einstellungen/vorlagen");
  await A.button("Sie").first().click();
  await a.fill("#t-subject", "Honorarnote ${rechnungsnummer} vom ${datum}");
  await A.button("Speichern").click();
  await A.text("Vorlage gespeichert").waitFor();
  await A.text("Honorarnote ${rechnungsnummer}").waitFor();
  step("A: session field added, renamed, reordered; mail template edited");

  // ---- A: sync ----
  // a new practice connects to the default server by itself (here: the local one, VITE_SYNC_SERVER)
  await A.go("/einstellungen/geraete");
  await A.text("verbunden, alles übertragen").waitFor({ timeout: 30000 });
  step("A: the new practice connected to the default sync server by itself, with its access code");
  const used = spawnSync(join(bin, "easyprax-sync"), ["list-codes"], { env: { ...process.env, EASYPRAX_SYNC_DATA: join(run, "sync") }, encoding: "utf8" }).stdout;
  if (!/used .* practice /.test(used) || used.includes(accessCode)) throw new Error(`list-codes: ${used}`);
  await a.locator("summary", { hasText: "Erweitert" }).click();
  await a.fill("#sy-url", "http://127.0.0.1:9");
  await expecting("offline", async () => {
    await a.locator("form").getByRole("button", { name: "Speichern" }).click();
    await A.text("nicht erreichbar").waitFor({ timeout: 30000 });
  });
  await a.fill("#sy-url", syncUrl);
  await a.locator("form").getByRole("button", { name: "Speichern" }).click();
  await A.text("verbunden, alles übertragen").waitFor({ timeout: 30000 });
  step("A: sync configured, idle");
  await shot(A, "a-sync");

  // ---- pairing: A offers, B joins ----
  await A.go("/einstellungen/geraete");
  await A.button("Gerät hinzufügen").click();
  await a.locator("dialog[open] img.qr").waitFor();
  const code = (await a.locator("dialog[open] .keyshow li b").allTextContents()).join("-");
  if (code.split("-").length !== 8) throw new Error(`pairing code has ${code.split("-").length} groups`);
  const qrOk = await a.locator("dialog[open] img.qr").evaluate((img) => img.complete && img.naturalWidth > 0);
  if (!qrOk) throw new Error("the QR code image did not load");
  await shot(A, "a-pairing-code");

  B = await device("B", pB);
  const b = B.page;
  await B.go("/");
  await B.button(/Gerät zu bestehender Praxis/).click();
  await b.locator("#join-code-0").focus();
  await b.keyboard.insertText(code.toLowerCase());
  if ((await b.inputValue("#join-url")) !== syncUrl) throw new Error("join: the default sync server is not prefilled");
  await b.fill("#join-device", "Handy B");
  await b.fill("#join-pp-1", PASS_B);
  await b.fill("#join-pp-2", PASS_B);
  await B.button("Verbinden").click();
  await b.locator(".checknumber").waitFor({ timeout: 30000 });
  await a.locator("dialog[open] .checknumber").waitFor({ timeout: 30000 });
  const [numA, numB] = [await a.locator("dialog[open] .checknumber").textContent(), await b.locator(".checknumber").textContent()];
  if (!/^\d{6}$/.test(numA) || numA !== numB) throw new Error(`check numbers differ: A ${numA}, B ${numB}`);
  await shot(A, "a-pairing-check");
  await shot(B, "b-pairing-check");
  await A.button("Stimmt überein").click();
  await b.locator("nav.main").waitFor({ timeout: 60000 });
  await A.text("gehört jetzt zur Praxis").first().waitFor();
  await A.button("Fertig").click();
  step(`pairing: both devices showed ${numA}; B is unlocked`);

  // ---- B has A's data ----
  await B.sync();
  await B.go("/klienten");
  await b.getByRole("link", { name: "Klient:in öffnen: Vera Versuch" }).first().click();
  await b.getByRole("heading", { name: "Vera Versuch" }).waitFor();
  await B.text("Erstes Gespräch").waitFor();
  await b.getByRole("link", { name: String(number1), exact: true }).click();
  await B.pdfDrawn();
  await shot(B, "b-invoice-from-a");
  await B.go("/einstellungen/praxis");
  await b.locator("img.thumb").waitFor({ timeout: 20000 });
  await B.go("/einstellungen/geraete");
  await B.text("Laptop A").waitFor();
  await B.text("Handy B").waitFor();
  step("B: shows A's client, session, invoice PDF, logo and both devices");
  await shot(B, "b-devices");

  // ---- edits travel both ways ----
  await B.go(`${clientPath}/bearbeiten`);
  await b.fill("#c-phone", "+43 660 0000042");
  await B.button("Speichern").click();
  await b.getByRole("link", { name: "Neue Sitzung" }).waitFor();
  await B.sync();
  await A.sync();
  await A.go(clientPath);
  await A.text("+43 660 0000042").waitFor();
  await A.go(`${clientPath}/bearbeiten`);
  await a.fill("#c-occ", "Tischlerin");
  await A.button("Speichern").click();
  await a.getByRole("link", { name: "Neue Sitzung" }).waitFor();
  await A.sync();
  await B.sync();
  await B.go(clientPath);
  await B.text("Tischlerin").waitFor();
  await B.text("+43 660 0000042").waitFor();
  step("sync: B's edit reached A and A's edit reached B");

  // ---- data import on A (real core: checked by the form rules, one transaction), arrives on B by sync ----
  await A.go("/einstellungen/import");
  await a.fill("#imp-text", "Nachname\tVorname\tE-Mail\nImport\tIda\tida.import@example.at\nImport\tUdo\tkaputt\n");
  await A.button("Vorschau").click();
  await A.text("„kaputt“ ist keine E-Mail-Adresse").waitFor();
  // a refused cell stays empty; the row itself would still be imported
  await a.fill("#imp-text", "Nachname\tVorname\tE-Mail\nImport\tIda\tida.import@example.at\nImport\tUdo\tudo.import@example.at\n");
  await A.button("Vorschau").click();
  await A.text("keine übersprungen").waitFor();
  await A.button("2 Klient:innen importieren").click();
  await a.locator("dialog[open]").getByRole("button", { name: "Importieren" }).click();
  await A.text("Klient:innen: 2 neu importiert.").waitFor();
  await a.getByLabel("Sitzungen", { exact: true }).check();
  await a.fill("#imp-text", "Kürzel;Datum;Dauer;Notiz\nIdIm;01.03.2025;50;\"Importiert (Smoke-Test)\nzweite Zeile\"\n");
  await A.button("Vorschau").click();
  await A.text("keine übersprungen").waitFor();
  await A.button("1 Sitzungen importieren").click();
  await a.locator("dialog[open]").getByRole("button", { name: "Importieren" }).click();
  await A.text("Sitzungen: 1 neu importiert.").waitFor();
  await shot(A, "a-import");
  await A.sync();
  await B.sync();
  await B.go("/klienten");
  await b.getByRole("link", { name: "Import" }).first().waitFor();
  await B.go("/sitzungen");
  await b.selectOption('select[aria-label="Jahr"]', ""); // current year by default; the import is from 2025
  await B.text("Importiert (Smoke-Test)").waitFor();
  step("import: 2 clients and 1 session imported on A (errors block it first), synced to B");

  // ---- both finalise one invoice each: distinct consecutive numbers ----
  await B.go(`/rechnungen/neu?klient=${clientPath.split("/").pop()}`);
  await b.waitForFunction(() => document.querySelector("#i-amount")?.value === "95,50");
  await B.button("Speichern").click();
  await B.button("Ohne E-Mail abschließen").waitFor();
  const invoiceB = new URL(b.url()).hash.slice(1);
  await B.button("Ohne E-Mail abschließen").click();
  await B.button("Abschließen").click();
  await b.getByRole("heading", { name: "Rechnungen" }).waitFor({ timeout: 30000 });
  await B.go(invoiceB);
  await b.getByRole("heading", { name: "Abgeschlossen" }).waitFor({ timeout: 30000 });
  const numberB = Number((await b.locator("h1").textContent()).replace(/\D/g, ""));
  await A.go(invoice2);
  await A.button("Ohne E-Mail abschließen").click();
  await A.button("Abschließen").click();
  await a.getByRole("heading", { name: "Rechnungen" }).waitFor({ timeout: 30000 });
  await A.go(invoice2);
  await a.getByRole("heading", { name: "Abgeschlossen" }).waitFor({ timeout: 30000 });
  const numberA = Number((await a.locator("h1").textContent()).replace(/\D/g, ""));
  if ([number1, numberB, numberA].join() !== [number1, number1 + 1, number1 + 2].join()) throw new Error(`invoice numbers not consecutive: ${number1}, B ${numberB}, A ${numberA}`);
  await A.sync();
  await A.go("/rechnungen");
  await a.getByRole("link", { name: String(numberB), exact: true }).waitFor();
  await shot(A, "a-invoices");
  step(`numbers: ${number1} (A), ${numberB} (B), ${numberA} (A)`);

  // ---- edit a final invoice on A, then send nothing: a new version, the earlier PDF stays, B sees both ----
  const invoiceOf = async (port, number) => (await coreCall(port, "list", { type: "invoice" })).ok.find((i) => i.number === number);
  const edited = await invoiceOf(pA, numberA);
  await A.go(`/rechnungen/${edited.id}`);
  await A.button("Bearbeiten").click();
  await a.locator("dialog[open]").getByRole("button", { name: "Bearbeiten" }).click();
  await a.getByRole("heading", { name: `Rechnung ${numberA} bearbeiten` }).waitFor();
  await a.fill("#i-remarks", "Neue Fassung (Smoke-Test)");
  await A.button("Neue Fassung speichern").click();
  await a.getByRole("heading", { name: "Frühere Fassungen" }).waitFor({ timeout: 30000 });
  await A.button("Ansehen").click();
  await A.pdfDrawn("dialog[open]");
  await shot(A, "a-earlier-version");
  await a.locator("dialog[open]").getByRole("button", { name: "Schließen" }).click();
  await A.sync();
  await B.sync();
  await B.go(`/rechnungen/${edited.id}`);
  await B.button("Ansehen").click();
  await B.pdfDrawn("dialog[open]");
  const seenByB = await invoiceOf(pB, numberA);
  if (seenByB.remarks !== "Neue Fassung (Smoke-Test)" || seenByB.versions.map((v) => v.current).join() !== "false,true") throw new Error(`B does not have the new version: ${JSON.stringify(seenByB.versions)}`);
  step("final invoice edited on A: number kept, both PDFs open on B");

  // ---- "Daten vernichten" on A: a client whose last session is more than 10 years ago ----
  const put = async (type, fields) => (await coreCall(pA, "save", { type, fields })).ok.id;
  const old = await put("client", { first_name: "Berta", last_name: "Altfall", email: "berta@example.at" });
  const oldSession = await put("session", { client_id: old, date: "2014-03-03", minutes: 50 });
  const oldInvoice = (await coreCall(pA, "invoice_finalize", { id: await put("invoice", { client_id: old, session_id: oldSession, remarks: "Altfall" }) })).ok;
  await A.sync();
  await B.sync();
  if (!(await coreCall(pB, "get", { type: "client", id: old })).ok) throw new Error("B never had the old client");
  await A.go("/");
  await a.getByRole("heading", { name: "Aufbewahrungsfrist abgelaufen (1)" }).waitFor();
  await a.getByRole("link", { name: "Altfall Berta" }).last().click();
  await A.button("Daten vernichten …").click();
  if (await A.button("Endgültig vernichten").isEnabled()) throw new Error("destroying without the typed word");
  await a.fill("#destroy-word", "VERNICHTEN");
  await shot(A, "a-destroy");
  await A.button("Endgültig vernichten").click();
  await A.text("Vernichtet: alle Daten der Person und 1 Sitzung").waitFor({ timeout: 30000 });
  await A.sync();
  await B.sync();
  for (const port of [pA, pB]) {
    const all = JSON.stringify(await Promise.all(["client", "session", "invoice", "mail_log"].map((type) => coreCall(port, "list", { type }))));
    if (/Altfall|berta@/.test(all) || all.includes(old) || all.includes(oldSession)) throw new Error(`the destroyed client is still on ${port}`);
    const left = await invoiceOf(port, oldInvoice.number);
    if (!left?.anonymized || left.amount !== oldInvoice.amount) throw new Error("the anonymised invoice is missing or changed");
  }
  await B.go(`/rechnungen/${oldInvoice.id}`);
  await b.getByText("anonymisiert", { exact: true }).first().waitFor();
  await shot(B, "b-anonymous-invoice");
  await A.go("/rechnungen"); // the next step locks and expects to come back to this list
  await a.getByRole("link", { name: String(numberB), exact: true }).waitFor();
  step("client destroyed on A: gone on B too, its invoice stays anonymised");

  // ---- A: verify calendar, finance, waitlist, groups, export ----
  for (const [name, hash, wait] of [
    ["calendar", "/kalender", ".cal-week"],
    ["finance", "/finanzen", ".fin-tabs"],
    ["waitlist", "/warteliste", ".card"],
    ["groups", "/gruppen", ".card"],
    ["export", "/einstellungen/export", ".card"],
  ]) {
    await A.go(hash);
    await a.locator(wait).first().waitFor();
    await shot(A, `a-${name}`);
  }
  await A.go("/rechnungen");
  await a.getByRole("link", { name: String(numberB), exact: true }).waitFor();
  step("A: calendar, finance, waitlist, groups, and export pages verified");

  // ---- A: lock and unlock ----
  await expecting("locked", async () => {
    await A.button("Sperren").click();
    await a.getByRole("heading", { name: "Entsperren" }).waitFor();
    await a.waitForTimeout(500);
  });
  await a.fill("#unlock-pp", "falsche passphrase 1");
  await expecting("wrong_passphrase", async () => {
    await A.button("Entsperren").click();
    await A.text("Passwort").nth(0).waitFor();
    await a.locator(".msg.error").first().waitFor({ timeout: 30000 });
  });
  await shot(A, "a-unlock-wrong");
  await a.fill("#unlock-pp", PASS_A);
  await A.button("Entsperren").click();
  await a.locator("nav.main").waitFor({ timeout: 30000 });
  await a.getByRole("link", { name: String(numberB), exact: true }).waitFor();
  step("A: locked, wrong passphrase refused, unlocked again on the same page");

  // ---- phone width on A ----
  await a.setViewportSize({ width: 390, height: 844 });
  for (const [name, hash, wait] of [["dashboard", "/", ".cards"], ["clients", "/klienten", "table.reflow tbody tr"], ["invoices", "/rechnungen", "table.reflow tbody tr"],
    ["client", clientPath, "table.reflow"], ["invoice", invoice1, ".pdf canvas"], ["security", "/einstellungen/sicherheit", ".msg, .card"]]) {
    await A.go(hash);
    await a.locator(wait).first().waitFor();
    if (hash === invoice1) await A.pdfDrawn();
    if (await a.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1)) problems.push(`phone: ${hash} scrolls sideways`);
    await shot(A, `phone-${name}`);
  }
  await a.setViewportSize({ width: 1280, height: 900 });

  // ---- C: recovery with the 14 groups from the setup ----
  C = await device("C", pC);
  const c = C.page;
  await C.go("/");
  await C.button(/Mit Wiederherstellungsschlüssel/).click();
  if ((await c.inputValue("#rc-url")) !== syncUrl) throw new Error("recovery: the default sync server is not prefilled");
  await c.locator("#rc-key-0").focus();
  await c.keyboard.insertText(groups.join(" ").toLowerCase());
  await c.waitForFunction(() => document.querySelectorAll(".keygroups input.good").length === 14);
  await c.fill("#rc-device", "Ersatzgerät C");
  await c.fill("#rc-pp-1", PASS_C);
  await c.fill("#rc-pp-2", PASS_C);
  await shot(C, "c-recover");
  await C.button("Wiederherstellen").click();
  await c.locator("nav.main").waitFor({ timeout: 60000 });
  await C.sync();
  await C.go(clientPath);
  await c.getByRole("heading", { name: "Vera Versuch" }).waitFor();
  await C.text("Tischlerin").waitFor();
  await c.getByRole("link", { name: String(numberA), exact: true }).click();
  await C.pdfDrawn();
  await C.go("/einstellungen/geraete");
  await C.text("Ersatzgerät C").waitFor();
  if ((await c.locator("table.reflow tbody tr").count()) !== 3) throw new Error("C should list three devices");
  step("C: recovered with the recovery key; client, invoices and three devices are there");
  await shot(C, "c-devices");

  // ---- server gone: with sync configured an invoice cannot be finalised, it stays a draft ----
  await C.go(`/rechnungen/neu?klient=${clientPath.split("/").pop()}`);
  await c.waitForFunction(() => document.querySelector("#i-amount")?.value === "95,50");
  await C.button("Speichern").click();
  await C.button("Ohne E-Mail abschließen").waitFor();
  stopping = true; // the sync server is stopped on purpose now
  children[0].kill();
  await new Promise((r) => setTimeout(r, 500));
  for (const code of ["offline_multi_device", "offline", "sync_error"]) expected.add(code);
  await C.button("Ohne E-Mail abschließen").click();
  await C.button("Abschließen").click();
  await C.text("Zum Abschließen ist eine Verbindung zum Sync-Server nötig").waitFor({ timeout: 30000 });
  await a.waitForTimeout(300);
  if (!(await C.button("Ohne E-Mail abschließen").count())) throw new Error("the invoice did not stay a draft without the server");
  step("C: without the sync server the invoice cannot be finalised and stays a draft");
  await shot(C, "c-offline-finalize");
} catch (e) {
  problems.push(`smoke run stopped: ${e.message}`);
  for (const d of [A, B, C]) if (d) await d.page.screenshot({ path: join(out, `99-failure-${d.name}.png`), fullPage: true }).catch(() => {});
} finally {
  stopping = true;
  await browser.close();
  server.close();
  for (const child of children) child.kill();
}

if (coreErrors.length) console.log(`\nErrors answered by the core:\n${coreErrors.map((e) => `  - ${e}`).join("\n")}`);
if (problems.length) {
  console.error(`\n${problems.length} problem(s):\n${problems.map((p) => `  - ${p}`).join("\n")}\n(data and logs: ${run})`);
  process.exit(1);
}
console.log(`\nSmoke test with the real core OK: ${n} screenshots in ${out}`);
