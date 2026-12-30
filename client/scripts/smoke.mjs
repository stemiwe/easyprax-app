// Smoke test of the built app (dist/) with the mock core in a real browser: serves dist under a sub-path with the
// app's CSP, walks through setup, creates a client, a session and an invoice, and takes screenshots at desktop and
// phone width. Needs Chrome or Chromium on the machine (CHROME=/path overrides). Run: npm run build && npm run smoke
import { createServer } from "node:http";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(root, "dist");
const out = process.env.SMOKE_OUT ?? resolve(root, "../../../tmp/easyprax/ui");
const chrome = process.env.CHROME ?? ["/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"].find(existsSync);
const tauriConf = JSON.parse(readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8"));
const CSP = tauriConf.app.security.csp;
const BASE = "/some/sub/path/";
const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2", ".json": "application/json" };
const PASS = "korrekt pferd batterie 9";

if (!existsSync(join(dist, "index.html"))) throw new Error("dist/ is missing: run `npm run build` first");
if (!chrome) throw new Error("no Chrome/Chromium found (set CHROME=/path/to/browser)");
mkdirSync(out, { recursive: true });

const server = createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  if (!path.startsWith(BASE)) { res.writeHead(404).end(); return; }
  const file = normalize(join(dist, path.slice(BASE.length) || "index.html"));
  if (!file.startsWith(dist) || !existsSync(file)) { res.writeHead(404).end(); return; }
  res.writeHead(200, { "Content-Type": TYPES[extname(file)] ?? "application/octet-stream", "Content-Security-Policy": CSP }).end(readFileSync(file));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}${BASE}`;

const browser = await chromium.launch({ executablePath: chrome, headless: true });
const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: "de-AT" });
// no guided tour in the scripts (it would cover the pages they click through)
await context.addInitScript(() => { try { localStorage.setItem("easyprax.tour", "off"); localStorage.setItem("easyprax.terms", JSON.stringify({ version: "9999-12-31", at: new Date().toISOString() })); } catch { /* opaque origin */ } });
const page = await context.newPage();
const problems = [];
page.on("console", (m) => { if (m.type() === "error" || /Content Security Policy/i.test(m.text())) problems.push(`console: ${m.text()}`); });
page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
page.on("requestfailed", (r) => problems.push(`request failed: ${r.url()} ${r.failure()?.errorText}`));
page.on("request", (r) => { if (!r.url().startsWith(url) && !/^(data|blob):/.test(r.url())) problems.push(`request outside the app: ${r.url()}`); });

let n = 0;
const shot = async (name) => { await page.waitForTimeout(250); await page.screenshot({ path: join(out, `${String(++n).padStart(2, "0")}-${name}.png`), fullPage: true }); };
const text = (t) => page.getByText(t, { exact: false }).first();
const step = (msg) => console.log(`· ${msg}`);

try {
  // ---- Nutzungsbedingungen: a fresh device sees them first and gets on only after ticking the box ----
  {
    const fresh = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: "de-AT" });
    const p = await fresh.newPage();
    await p.goto(url);
    await p.getByRole("heading", { name: "Nutzungsbedingungen" }).waitFor();
    const go = p.getByRole("button", { name: "Zustimmen und weiter" });
    if (!(await go.isDisabled())) throw new Error("terms: button enabled before the box is ticked");
    await p.screenshot({ path: join(out, "00-terms.png"), fullPage: true });
    await p.getByLabel(/stimme ihnen zu/).check();
    await go.click();
    await p.getByText("Willkommen").first().waitFor();
    await p.reload();
    await p.getByText("Willkommen").first().waitFor();
    await fresh.close();
    step("terms gate, accept, remembered");
  }

  // ---- first start and setup ----
  await page.goto(url);
  await text("Willkommen").waitFor();
  await shot("start");
  await page.getByRole("button", { name: /Neue Praxis einrichten/ }).click();
  await page.fill("#su-name", "Praxis Sonnenhof");
  await page.fill("#su-device", "Laptop Praxis");
  await page.fill("#su-pp-1", "kurz");
  await text("Noch 8 Zeichen").waitFor();
  await page.fill("#su-pp-1", PASS);
  await page.fill("#su-pp-2", PASS);
  await shot("setup-form");
  await page.getByRole("button", { name: "Weiter" }).click();
  await page.locator(".keyshow li b").first().waitFor();
  const groups = await page.locator(".keyshow li b").allTextContents();
  if (groups.length !== 14) throw new Error(`expected 14 groups, got ${groups.length}`);
  await shot("setup-recovery-key");
  await page.getByRole("button", { name: "Wiederherstellungsblatt drucken" }).click();
  await page.locator("dialog[open] .pdf canvas").first().waitFor();
  await page.waitForTimeout(800);
  await shot("setup-recovery-sheet");
  await page.getByRole("button", { name: "Schließen" }).click();
  await page.getByLabel("Das Blatt ist gedruckt").check();
  await page.getByRole("button", { name: "Weiter" }).click();
  for (const label of await page.locator(".keygroups label").all()) {
    const index = Number((await label.textContent()).replace(/\D/g, "")) - 1;
    await label.locator("input").fill(groups[index].toLowerCase());
  }
  await shot("setup-confirm");
  await page.getByRole("button", { name: "Einrichtung abschließen" }).click();
  await page.locator("nav.main").waitFor();
  await page.locator(".cards").getByRole("link", { name: "Klient:innen" }).waitFor(); // dashboard cards
  step("setup done, unlocked");
  await shot("dashboard");

  // ---- client ----
  await page.locator("nav.main").getByRole("link", { name: "Klient:innen", exact: true }).click();
  await page.locator("table.reflow tbody tr").first().waitFor();
  await shot("clients");
  // a finished client: listed under "abgeschlossene" (grey), its form shows the box ticked; the action icon reopens it
  await page.selectOption('select[aria-label="Anzeigen"]', "ended");
  if (!(await page.locator("tr.closed").count())) throw new Error("closed client: row not grey");
  await page.getByRole("link", { name: "Bearbeiten: Ada Vorlage" }).click();
  if (!(await page.isChecked("#c-ended"))) throw new Error("closed client: box not ticked");
  await page.getByRole("link", { name: "Abbrechen" }).click();
  await page.locator("nav.main").getByRole("link", { name: "Klient:innen", exact: true }).click();
  await page.locator("table.reflow tbody tr").first().waitFor();
  await page.selectOption('select[aria-label="Anzeigen"]', "all");
  await page.getByRole("button", { name: "Ada Vorlage: wieder aktiv setzen" }).click();
  await text("Ada Vorlage: wieder aktiv.").waitFor();
  await page.getByRole("button", { name: "Ada Vorlage: als abgeschlossen markieren" }).click();
  await text("Ada Vorlage: abgeschlossen.").waitFor();
  await shot("clients-all");
  await page.selectOption('select[aria-label="Anzeigen"]', "active");
  step("closed client: grey, box ticked, toggled from the list");
  await page.getByRole("link", { name: "Neu", exact: true }).click();
  await page.getByRole("button", { name: "Speichern", exact: true }).click();
  await text("Bitte die markierten Felder prüfen").waitFor();
  await page.fill("#c-first", "Vera");
  await page.fill("#c-last", "Versuch");
  await page.selectOption("#c-gender", "F");
  await page.fill("#c-email", "vera.versuch@example.at");
  await page.fill("#c-fee", "95,5");
  // birth date: own calendar opens at 1983 when empty; typing works too
  await page.getByRole("button", { name: "Kalender öffnen" }).click();
  if ((await page.getByRole("combobox", { name: "Jahr" }).inputValue()) !== "1983") throw new Error("birth calendar not at 1983");
  await page.locator(".datepop-grid button", { hasText: /^5$/ }).click();
  if ((await page.inputValue("#c-birth")) !== "05.01.1983") throw new Error("picked birth date not shown");
  await page.fill("#c-birth", "7.3.1984"); await page.locator("#c-birth").blur();
  if ((await page.inputValue("#c-birth")) !== "07.03.1984") throw new Error("typed birth date not normalised");
  // "Abgeschlossen": a plain checkbox, no date (the end is the last session)
  if (await page.isChecked("#c-ended")) throw new Error("new client ticked as closed");
  await page.fill("#c-icd", "F32");
  await page.locator(".icd-list li").first().waitFor({ timeout: 20000 });
  await shot("client-form-icd");
  await page.locator(".icd-list li").first().dispatchEvent("pointerdown");
  await page.locator(".icd-chip").first().waitFor();
  await page.getByRole("button", { name: "Speichern", exact: true }).click();
  await page.getByRole("heading", { name: "Vera Versuch" }).waitFor();
  if (!(await page.locator("dl").nth(1).textContent()).includes("95,50 €")) throw new Error("fee not shown as 95,50 €");
  if (await page.getByRole("heading", { name: "Vera Versuch" }).locator(".tag").count()) throw new Error("new client shown as abgeschlossen");
  if (!(await page.locator("dl").first().textContent()).includes("07.03.1984")) throw new Error("birth date not saved");
  step("client created");
  await shot("client-detail");
  await page.getByRole("button", { name: "Anzeigen", exact: true }).click();
  await page.locator("code.pw").waitFor();
  // files on the client: add two, remove one
  await page.locator('.files input[type="file"]').first().setInputFiles([
    { name: "befund.pdf", mimeType: "application/pdf", buffer: Buffer.from("%PDF-1.4 smoke") },
    { name: "notiz.txt", mimeType: "text/plain", buffer: Buffer.from("hallo") },
  ]);
  await text("2 Dateien hinzugefügt.").waitFor();
  await page.getByRole("button", { name: "notiz.txt entfernen" }).click();
  await page.locator("dialog[open]").getByRole("button", { name: "Entfernen" }).click();
  await text("Datei entfernt.").waitFor();
  if ((await page.locator(".filelist li").count()) !== 1) throw new Error("files: one should be left");
  await shot("client-files");
  step("client files added and removed");
  // ClientDetail tabs: Berichte, Anträge & Kontingente, Chronologie
  for (const [slug, label] of [
    ["reports", "Berichte"],
    ["applications", "Anträge & Kontingente"],
    ["chronology", "Chronologie"],
  ]) {
    await page.getByRole("tab", { name: label, exact: true }).click();
    await page.locator(".card").first().waitFor();
    await shot(`client-tab-${slug}`);
  }
  await page.getByRole("tab", { name: "Übersicht", exact: true }).click();
  await page.getByRole("link", { name: "Neue Sitzung" }).waitFor();
  step("client detail tabs verified");

  // ---- session and invoice ----
  await page.getByRole("link", { name: "Neue Sitzung" }).click();
  await page.selectOption("#s-kind", { index: 1 }); // the kind is required (2026-12-08)
  await page.locator(".rt-area").first().fill("Erstes Gespräch (Smoke-Test).");
  await shot("session-form");
  await page.getByRole("button", { name: "Speichern", exact: true }).click();
  await page.getByRole("button", { name: "Rechnung erstellen" }).waitFor();
  await shot("session-detail");
  await page.getByRole("button", { name: "Rechnung erstellen" }).click();
  await page.locator(".pdf canvas").first().waitFor();
  await page.waitForTimeout(800);
  step("invoice draft with PDF preview");
  await shot("invoice-draft");
  await page.fill("#i-units", "2");
  await page.waitForFunction(() => document.querySelector("#i-amount")?.value === "191,00");
  await shot("invoice-form");
  await page.getByRole("button", { name: "Speichern", exact: true }).click();
  await page.getByRole("button", { name: "Senden" }).click();
  await page.locator("dialog[open] #mail-body").waitFor();
  await shot("invoice-send-preview");
  const sentHash = new URL(page.url()).hash;
  await page.getByRole("button", { name: "Jetzt verschicken" }).click();
  // closing/sending a draft returns to the invoice overview; reopen the sent invoice to check detail + print
  await page.getByRole("heading", { name: "Rechnungen" }).waitFor();
  await page.locator(`a[href="${sentHash}"]`).first().click();
  await page.getByRole("heading", { name: "Verschickt" }).waitFor();
  await page.getByRole("button", { name: "Als bezahlt markieren" }).click();
  await page.getByRole("button", { name: "Zurück auf offen" }).waitFor();
  await page.locator(".pdf canvas").first().waitFor();
  await page.waitForTimeout(600);
  step("invoice sent, final, paid");
  await shot("invoice-final");
  // printing: the PDF pages go into a print-only container, then the print dialog opens (stubbed here)
  await page.evaluate(() => { window.print = () => { window.printed = true; }; });
  await page.getByRole("button", { name: "Drucken" }).click();
  await page.waitForFunction(() => window.printed === true);
  await page.emulateMedia({ media: "print" });
  if ((await page.locator(".print-pages img").count()) !== 1 || !(await page.locator(".print-pages img").isVisible()) || (await page.locator("nav.main").isVisible())) throw new Error("print view is wrong");
  await shot("invoice-print");
  await page.emulateMedia({ media: null });
  await page.evaluate(() => window.dispatchEvent(new Event("afterprint")));
  if (await page.locator(".print-pages").count()) throw new Error("print pages were not removed");
  step("print view from memory");
  await page.getByRole("link", { name: "Rechnungen", exact: true }).first().click();
  await page.locator("table.reflow tbody tr").first().waitFor();
  await shot("invoices");
  // filters instead of the pills; the row count above the table
  await page.selectOption('select[aria-label="Status"]', "entwurf");
  await page.locator(".listinfo").getByText("gefiltert aus").waitFor();
  await page.getByRole("button", { name: "Filter löschen" }).click();
  await page.fill('input[aria-label="Klient:in enthält"]', "Versuch");
  await page.locator("table.reflow tbody tr").first().waitFor();
  await shot("invoices-filtered");
  await page.getByRole("button", { name: "Filter löschen" }).click();
  step("invoice filters and row count");
  // session form: "Speichern & Rechnung erstellen" is the default (Enter) and opens the new draft
  await page.goto(`${url}#/sitzungen/neu`);
  await page.locator("#s-client").waitFor();
  await page.locator("#s-client").fill("vers");
  await page.getByRole("option", { name: /Versuch Vera/ }).click();
  await page.selectOption("#s-kind", { index: 1 });
  await page.locator(".rt-area").first().fill("Zweite Sitzung (Smoke-Test).");
  await shot("session-form-with-invoice");
  await page.locator("#s-date").press("Enter");
  await page.locator(".pdf canvas").first().waitFor();
  await text("Sitzung gespeichert, Rechnungsentwurf erstellt.").waitFor();
  await page.locator('a[href*="/sitzungen/"]').first().click();
  await page.getByRole("link", { name: "Bearbeiten" }).click();
  await page.locator("#s-min").waitFor();
  if (await page.getByRole("button", { name: /Rechnung erstellen/ }).count()) throw new Error("session with invoice still offers a new one");
  await page.getByRole("link", { name: "Zur Rechnung" }).waitFor();
  step("session saved with invoice draft in one go; then only Speichern");

  // ---- calendar, finance, waitlist, groups ----
  for (const [name, path, wait] of [
    ["calendar", "/kalender", ".cal-week"],
    ["calendar-video", "/kalender/videolinks", ".card"],
    ["finance", "/finanzen", ".fin-tabs"],
    ["waitlist", "/warteliste", ".card"],
    ["groups", "/gruppen", ".card"],
  ]) {
    await page.goto(`${url}#${path}`);
    await page.locator(wait).first().waitFor();
    await shot(name);
  }
  // also step through Finance sub-tabs
  for (const tabLabel of ["Buchungen", "Wiederkehrend", "Fahrtenbuch", "USt-Übersicht", "Bankimport"]) {
    await page.goto(`${url}#/finanzen`);
    await page.getByRole("tab", { name: tabLabel, exact: true }).click();
    await page.locator(".card").first().waitFor();
  }
  step("calendar, video links, finance, waitlist, groups verified");

  // ---- settings and system ----
  for (const [name, path] of [["praxis", "/einstellungen/praxis"], ["klientenfelder", "/einstellungen/klientenfelder"], ["rechnungen", "/rechnungen/einstellungen"], ["sitzungsfelder", "/sitzungen/einstellungen"],
    ["sitzungsarten", "/sitzungen/einstellungen/arten"], ["sitzungsdauer", "/sitzungen/einstellungen/dauer"], ["oberflaeche", "/einstellungen/oberflaeche"],
    ["vorlagen", "/rechnungen/einstellungen/vorlagen"], ["versand", "/einstellungen/versand"], ["export", "/einstellungen/export"],
    ["finanzen", "/einstellungen/finanzen"], ["berichte", "/einstellungen/berichte"]]) {
    await page.goto(`${url}#${path}`);
    await page.locator(".card").first().waitFor();
    await shot(`settings-${name}`);
  }
  await page.goto(`${url}#/`); // the statistics sit on the dashboard
  await page.locator("figure.chart svg").first().waitFor();
  await shot("statistics");
  await page.goto(`${url}#/einstellungen/geraete`);
  await text("verbunden, alles übertragen").waitFor(); // the new practice connected to the default server by itself
  await page.locator("summary", { hasText: "Erweitert" }).click();
  await page.getByRole("button", { name: "Speichern", exact: true }).click();
  await text("Server gespeichert").waitFor();
  await shot("system-sync");
  await page.goto(`${url}#/einstellungen/geraete`);
  await page.getByRole("button", { name: "Gerät hinzufügen" }).click();
  await page.locator("dialog[open] img.qr").waitFor();
  await shot("pairing-code");
  await page.locator("dialog[open] .checknumber").waitFor({ timeout: 15000 });
  await shot("pairing-check-number");
  await page.getByRole("button", { name: "Stimmt überein" }).click();
  await text("Neues Gerät (Demo)").waitFor();
  await page.getByRole("button", { name: "Fertig" }).click();
  step("second device paired");
  await shot("system-devices");
  for (const tab of ["sicherheit", "versand", "ueber"]) {
    await page.goto(`${url}#/einstellungen/${tab}`);
    await page.locator(".card, .msg").first().waitFor();
    await shot(`system-${tab}`);
  }

  // ---- data import: clients pasted from Excel, then sessions from a CSV file (Windows-1252, ;) ----
  await page.goto(`${url}#/einstellungen/import`);
  const clientRows = "Nachname\tVorname\tE-Mail\tGeburtsdatum\tHonorar\nImport\tIda\tida.import@example.at\t5.3.1983\t90\nImport\tUdo\tkaputt\t\t\n";
  await page.fill("#imp-text", clientRows);
  await page.getByRole("button", { name: "Vorschau" }).click();
  await text("„kaputt“ ist keine E-Mail-Adresse").waitFor();
  await text("keine übersprungen").waitFor();
  // one switch: everything, or only the rows and columns with a problem (the chosen side is filled)
  await page.getByRole("button", { name: "Nur Zeilen und Spalten mit Problemen" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".import-preview tbody tr").length === 1);
  if (await page.locator(".import-preview th", { hasText: "Honorar" }).count()) throw new Error("problem view still shows columns without problems");
  await shot("system-import-problems");
  await page.getByRole("button", { name: "Alle Daten zeigen" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".import-preview tbody tr").length === 2);
  await page.getByRole("button", { name: "2 Klient:innen importieren" }).click();
  await page.locator("dialog[open]").getByRole("button", { name: "Importieren" }).click();
  await text("Klient:innen: 2 neu importiert.").waitFor();
  await page.getByLabel("Sitzungen", { exact: true }).check();
  const csv = Buffer.from("Kürzel;Datum;Dauer;Notiz;Zweiter Text\r\nIdIm;01.03.2025;50;\"Erstgespräch;\r\nzweite Zeile\";ruhig\r\nUdIm;02.03.2025;;kurz;\r\n", "latin1");
  await page.setInputFiles("#imp-file", { name: "sitzungen.csv", mimeType: "text/csv", buffer: csv });
  await text("Gelesen: sitzungen.csv").waitFor();
  await text("keine übersprungen").waitFor();
  // the unknown column "Zweiter Text" is mapped by hand to the second session field
  const second = page.getByRole("combobox", { name: "Spalte Zweiter Text wird zu" });
  await second.selectOption({ label: "Verlauf" });
  await page.waitForFunction(() => [...document.querySelectorAll(".import-preview td")].some((td) => td.textContent === "ruhig"));
  await shot("system-import-sessions");
  await page.getByRole("button", { name: "2 Sitzungen importieren" }).click();
  await page.locator("dialog[open]").getByRole("button", { name: "Importieren" }).click();
  await text("Sitzungen: 2 neu importiert.").waitFor();
  // Word files (the mock makes up a folder with one file per client)
  await page.getByLabel("Sitzungen aus Word-Dateien").check();
  await page.getByRole("button", { name: "Ordner wählen …" }).click();
  await text("Protokolle (Beispiel)").first().waitFor();
  await text("altes Word-Format").waitFor();
  await shot("system-import-word");
  await page.getByRole("button", { name: /Datei\(en\) übernehmen$/ }).click();
  await page.locator("dialog[open]").getByRole("button", { name: "Importieren" }).click();
  await text("Word-Import:").waitFor();
  await page.goto(`${url}#/sitzungen`);
  await page.selectOption('select[aria-label="Jahr"]', ""); // the list shows the current year first; the import is from 2025
  await text("Erstgespräch;").first().waitFor();
  step("data import: clients pasted, sessions from a CSV file by Kürzel, Word files");

  // ---- lock and unlock ----
  await page.getByRole("button", { name: "Sperren" }).click();
  await page.getByRole("heading", { name: "Entsperren" }).waitFor();
  await page.fill("#unlock-pp", "falsche passphrase");
  await page.getByRole("button", { name: "Entsperren" }).click();
  await text("Das Passwort stimmt nicht").waitFor();
  await shot("unlock-wrong");
  await page.fill("#unlock-pp", PASS);
  await page.getByRole("button", { name: "Entsperren" }).click();
  await page.locator("nav.main").waitFor();
  step("lock and unlock");

  // ---- phone width ----
  await page.setViewportSize({ width: 390, height: 844 });
  for (const [name, hash, wait] of [["dashboard", "#/", ".cards"], ["clients", "#/klienten", "table.reflow tbody tr"], ["invoices", "#/rechnungen", "table.reflow tbody tr"],
    ["sessions", "#/sitzungen", "table.reflow tbody tr"], ["client-new", "#/klienten/neu", "#c-first"], ["settings-fields", "#/sitzungen/einstellungen", "table.fieldset"],
    ["system-devices", "#/einstellungen/geraete", "table.reflow tbody tr"]]) {
    await page.goto(`${url}${hash}`);
    await page.locator(wait).first().waitFor();
    const wide = await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
    if (wide) problems.push(`phone: ${hash} scrolls sideways`);
    await shot(`phone-${name}`);
  }
  await page.getByRole("button", { name: "Menü" }).click();
  await shot("phone-menu");
  await page.goto(`${url}#/rechnungen`);
  await page.locator("table.reflow tbody tr a").first().click();
  await page.locator(".pdf canvas").first().waitFor();
  await page.waitForTimeout(600);
  await shot("phone-invoice");

  // ---- the other two ways in, on a fresh page ----
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto("about:blank");
  await page.goto(url);
  await page.getByRole("button", { name: /Mit Wiederherstellungsschlüssel/ }).click();
  await page.fill("#rc-key-0", "ABCD-UUUU");
  await text("enthält ein Zeichen").waitFor();
  await page.getByRole("button", { name: "Demo-Schlüssel einfüllen" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".keygroups input.good").length === 14);
  await page.fill("#rc-device", "Neuer Laptop");
  await page.fill("#rc-pp-1", PASS);
  await page.fill("#rc-pp-2", PASS);
  await shot("recover");
  await page.getByRole("button", { name: "Wiederherstellen" }).click();
  await page.locator("nav.main").waitFor();
  step("recovery on a new device");
  await page.goto("about:blank");
  await page.goto(url);
  await page.getByRole("button", { name: /Gerät zu bestehender Praxis/ }).click();
  await page.locator("#join-code-0").focus();
  await page.keyboard.insertText("0123-4567-89ab-cdef-ghjk-mnpq-rstv-wxyz");
  await page.fill("#join-device", "Handy");
  await page.fill("#join-pp-1", PASS);
  await page.fill("#join-pp-2", PASS);
  await shot("join");
  await page.getByRole("button", { name: "Verbinden" }).click();
  await page.locator(".checknumber").waitFor();
  await shot("join-check-number");
  await page.locator("nav.main").waitFor({ timeout: 15000 });
  step("joined with a pairing code");

  // ---- self-update (mock: ?update=<version>) ----
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto("about:blank");
  await page.goto(`${url}?mock=unlocked&update=0.2.0#/einstellungen/ueber`);
  await page.locator(".updatebar").waitFor();
  await shot("update-banner");
  await page.locator(".updatebar").getByRole("button", { name: "Jetzt aktualisieren" }).click();
  await page.locator("dialog[open] .release-notes").waitFor();
  await shot("update-dialog");
  await page.locator("dialog[open]").getByRole("button", { name: "Jetzt aktualisieren" }).click();
  await page.locator("#unlock-pp").waitFor({ timeout: 15000 });   // locked for the install, then "restarted"
  await page.fill("#unlock-pp", "demo-passphrase-2026");
  await page.getByRole("button", { name: "Entsperren" }).click();
  await page.locator("nav.main").waitFor();
  await page.goto(`${url}?mock=unlocked&update=0.2.0#/einstellungen/ueber`);   // same page (hash only): mock now runs 0.2.0
  await page.getByRole("button", { name: "Nach Updates suchen" }).click();
  await text("easyPrax ist aktuell (Version 0.2.0)").waitFor();
  if (await page.locator(".updatebar").count()) problems.push("update banner still shown after the update");
  await shot("update-manual-check");
  step("update banner, install, manual check");

  // ---- hidden rc switch: 5 clicks on the version number, confirm, rc offered, switch off ----
  await page.goto("about:blank");
  await page.goto(`${url}?mock=unlocked&update_rc=0.2.0-rc.1#/einstellungen/ueber`);
  await text("Nach Updates suchen").waitFor();
  if (await page.locator(".updatebar").count()) problems.push("stable device sees an rc");
  if (await text("Testversionen (rc)").count()) problems.push("rc channel shown before the switch");
  const version = page.locator("button.versiontap");
  for (let i = 0; i < 5; i++) await version.click();
  await page.locator("dialog[open]").getByText("Testversionen (rc) erhalten?").waitFor();
  await shot("rc-confirm");
  await page.locator("dialog[open]").getByRole("button", { name: "Testversionen erhalten" }).click();
  await text("Testversionen (rc)").waitFor();
  await text("Neue Testversion 0.2.0-rc.1 verfügbar").waitFor();
  await page.locator(".updatebar").getByText("Neue Testversion 0.2.0-rc.1").waitFor();
  await shot("rc-on");
  await page.locator("dd.channel").getByRole("button", { name: "Ausschalten" }).click();
  await text("nur noch fertige Versionen").waitFor();
  if (await page.locator("dd.channel").count()) problems.push("rc channel line still shown after switching off");
  if (await page.locator(".updatebar").count()) problems.push("rc banner still shown after switching off");
  step("hidden rc switch on and off");
} catch (e) {
  problems.push(`smoke run stopped: ${e.message}`);
  await page.screenshot({ path: join(out, "99-failure.png"), fullPage: true }).catch(() => {});
} finally {
  await browser.close();
  server.close();
}

if (problems.length) {
  console.error(`\n${problems.length} problem(s):\n${problems.map((p) => `  - ${p}`).join("\n")}`);
  process.exit(1);
}
console.log(`\nSmoke test OK: ${n} screenshots in ${out}`);
