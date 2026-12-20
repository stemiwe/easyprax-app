// Screenshots for easyprax.at: the UI with the browser mock (made-up data only), 1440 px wide, 2 × density.
// Needs the dev server (npm run dev, port 1420) and Chrome. Run: node scripts/site-shots.mjs <out-dir>
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "playwright-core";

const out = process.argv[2];
if (!out) throw new Error("usage: site-shots.mjs <out-dir>");
mkdirSync(out, { recursive: true });
const url = process.env.APP_URL ?? "http://127.0.0.1:1420/";
const PASS = "korrekt pferd batterie 9";
const browser = await chromium.launch({ executablePath: process.env.CHROME ?? "/usr/bin/google-chrome", headless: true, args: ["--lang=de-AT"], env: { ...process.env, LANGUAGE: "de", LANG: "de_AT.UTF-8" } });
const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2, locale: "de-AT" });
// help boxes off: the pictures show the app, not its explanations
await context.addInitScript(() => localStorage.setItem("easyprax.look", JSON.stringify({ help: false })));
// no guided tour in the scripts (it would cover the pages they click through)
await context.addInitScript(() => { try { localStorage.setItem("easyprax.tour", "off"); localStorage.setItem("easyprax.terms", JSON.stringify({ version: "9999-12-31", at: new Date().toISOString() })); } catch { /* opaque origin */ } });
const page = await context.newPage();
const shot = async (name) => { await page.mouse.move(0, 899); await page.waitForTimeout(900); await page.screenshot({ path: join(out, `${name}.png`) }); console.log(name); };
const go = async (path) => { await page.evaluate((p) => { location.hash = p; }, path); await page.waitForTimeout(700); await page.evaluate(() => window.scrollTo(0, 0)); };

try {
  await page.goto(url);
  await page.getByRole("button", { name: /Neue Praxis einrichten/ }).click();
  await page.fill("#su-name", "Praxis Sonnenhof");
  await page.fill("#su-device", "Laptop Praxis");
  await page.fill("#su-pp-1", PASS);
  await page.fill("#su-pp-2", PASS);
  await page.getByRole("button", { name: "Weiter" }).click();
  await page.locator(".keyshow li b").first().waitFor();
  const groups = await page.locator(".keyshow li b").allTextContents();
  await shot("09-einrichtung");
  await page.getByLabel("Das Blatt ist gedruckt").check();
  await page.getByRole("button", { name: "Weiter" }).click();
  for (const label of await page.locator(".keygroups label").all()) {
    const index = Number((await label.textContent()).replace(/\D/g, "")) - 1;
    await label.locator("input").fill(groups[index].toLowerCase());
  }
  await page.getByRole("button", { name: "Einrichtung abschließen" }).click();
  await page.locator("nav.main").waitFor();
  const ack = page.getByRole("button", { name: "Verstanden" }); // no disk-encryption warning on the website
  await ack.waitFor(); await ack.click();
  await page.waitForTimeout(800);
  const toast = page.locator(".toasts button");
  while (await toast.count()) { await toast.first().click(); await page.waitForTimeout(400); }

  await go("/"); await shot("01-uebersicht");
  await go("/klienten"); await shot("02-klientinnen");
  const client = await page.locator('table a[href*="klienten/"]').first().getAttribute("href");
  await go(client.replace(/^.*#/, "")); await shot("akte");
  await go("/sitzungen"); await shot("03-sitzungen");
  const session = await page.locator('table a[href*="sitzungen/"]').first().getAttribute("href");
  await go(session.replace(/^.*#/, "").replace(/\/bearbeiten$/, "") + "/bearbeiten");
  const area = page.locator(".rt-area").first();
  await area.click();
  await page.keyboard.type("Konflikt in der Arbeit, Umgang mit Kritik (erfundener Demo-Text)");
  await page.keyboard.press("Enter");
  await page.locator('button[title*="ufzählung"]').first().click();
  for (const t of ["Auslöser der letzten Woche gesammelt", "Körperliche Anzeichen benannt", "Übung: Pause vor der Antwort"].entries()) { if (t[0]) await page.keyboard.press("Enter"); await page.keyboard.type(t[1]); }
  await page.evaluate(() => document.activeElement.blur());
  await shot("sitzung");
  await go("/rechnungen"); await shot("04-rechnungen");
  await page.locator('table a[href*="rechnungen/"]', { hasText: "Entwurf" }).first().click();
  await page.locator(".pdf canvas").first().waitFor({ timeout: 60000 }); await page.waitForTimeout(2500); await shot("rechnung");
  await go("/rechnungen/zahlungen");
  await page.locator("textarea").first().fill(["Verwendungszweck\tBetrag\tBuchungsdatum", "Rechnung 2026005 Beispiel\t110,00\t07.12.2026", "Honorar Rg. 2026002, danke!\t90,00\t04.12.2026", "Miete Dezember\t-650,00\t01.12.2026"].join("\n"));
  await page.getByRole("button", { name: /Vorschau|Prüfen/ }).first().click();
  await page.waitForTimeout(800);
  await page.locator("table").first().evaluate((t) => t.scrollIntoView({ block: "center" }));
  await shot("zahlungen");
  await go("/"); await page.locator(".stat-title").evaluate((h) => h.scrollIntoView({ block: "start" })); await shot("05-statistiken");

  // for the page "Bedienung"
  await go("/klienten/neu");
  await page.fill("#c-first", "Lena"); await page.fill("#c-last", "Beispiel");
  await page.selectOption("#c-gender", "F");
  await page.fill("#c-street", "Musterweg 5"); await page.fill("#c-zip", "1100"); await page.fill("#c-city", "Wien");
  await page.evaluate(() => document.activeElement.blur());
  await shot("10-neue-akte");
  await go("/rechnungen");
  await page.locator('table a[href*="rechnungen/"]', { hasText: "Entwurf" }).first().click();
  await page.locator(".pdf canvas").first().waitFor({ timeout: 60000 });
  await page.getByRole("button", { name: "Direkt senden" }).click();
  await page.locator("dialog[open] #mail-body").waitFor();
  await shot("11-senden");
  await page.keyboard.press("Escape");
  await go("/einstellungen/geraete");
  await page.getByRole("button", { name: "Gerät hinzufügen" }).click();
  await page.locator("dialog[open] img.qr").waitFor();
  await shot("12-geraet");
} finally {
  await browser.close();
}
