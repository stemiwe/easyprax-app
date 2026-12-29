<script lang="ts">
  import { href } from "../../lib/router.svelte";
  import { formatMoney, parseMoney } from "../../lib/format";
  import { app, errorText, loadPractice, save, term, toast } from "../../lib/state.svelte";
  import { NAMES, PASSWORD_NAMES, PASSWORD_VARIABLES, unknownVariables } from "../../lib/texts";
  import Field from "../../lib/components/Field.svelte";
  import Variables from "../../lib/components/Variables.svelte";

  const p = app.practice!;
  const initialDueMode: "date" | "text" | "none" =
    p.due_date_mode === "date" || p.due_date_mode === "text" || p.due_date_mode === "none"
      ? p.due_date_mode
      : p.show_due_date !== false ? "date" : "none";
  let f = $state({
    text_transfer: p.text_transfer, text_cash: p.text_cash, invoice_text: p.invoice_text, invoice_font: p.invoice_font,
    account_holder: p.account_holder, iban: p.iban, bic: p.bic,
    payment_term_days: p.payment_term_days as number | null, show_diagnosis: p.show_diagnosis, invoice_qr: !!p.invoice_qr,
    due_date_mode: initialDueMode, due_date_text: p.due_date_text ?? "",
    uid: p.uid, vat_note: p.vat_note,
    reminder_term_days: (p.reminder_term_days ?? 14) as number | null,
  });
  let fee = $state(formatMoney(p.default_fee));
  let reminderFee = $state(formatMoney(p.reminder_fee ?? "0.00"));
  let pattern = $state(p.invoice_password_pattern);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});
  const RICH = "Variablen und <b>fett</b>, <i>kursiv</i>, <u>unterstrichen</u> möglich.";
  const bad = (names: string[]) => `Unbekannte Variable: ${names.map((n) => `\${${n}}`).join(", ")}`;

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    for (const k of ["text_transfer", "text_cash", "invoice_text", "vat_note", "due_date_text"] as const) {
      const u = unknownVariables(f[k], NAMES, false);
      if (u.length) e[k] = bad(u);
    }
    const amount = parseMoney(fee || "0");
    if (amount === null || amount.startsWith("-")) e.default_fee = "Bitte einen Betrag eingeben, z. B. 90,00.";
    const pw = unknownVariables(pattern, PASSWORD_NAMES, false);
    if (pw.length) e.invoice_password_pattern = bad(pw);
    const days = f.payment_term_days;
    if (days === null || !Number.isInteger(days) || days < 0 || days > 365) e.payment_term_days = "Bitte eine ganze Zahl von 0 bis 365 eingeben.";
    const remDays = f.reminder_term_days;
    if (remDays === null || !Number.isInteger(remDays) || remDays < 1 || remDays > 90) e.reminder_term_days = "Bitte eine ganze Zahl von 1 bis 90 eingeben.";
    const remFee = parseMoney(reminderFee || "0");
    if (remFee === null || remFee.startsWith("-")) e.reminder_fee = "Bitte einen Betrag ab 0,00 eingeben.";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("practice", { ...f, show_due_date: f.due_date_mode === "date", due_date_text: f.due_date_text.trim(), default_fee: amount!, invoice_password_pattern: pattern.trim(), payment_term_days: days!, reminder_term_days: remDays!, reminder_fee: remFee!, uid: f.uid.trim(), account_holder: f.account_holder.trim(), iban: f.iban.trim(), bic: f.bic.trim() });
      await loadPractice();
      toast("Rechnungseinstellungen gespeichert.");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<ul class="explain muted">
  <li>Briefkopf, Logo und Stempel gelten für alle Dokumente: <a href={href("/einstellungen/praxis")}>Einstellungen → Allgemein → Praxis</a>.</li>
  <li>Hier stehen Honorar, Bankverbindung, Texte, Zahlungsziel, Passwort-Vorlage und Umsatzsteuer der Rechnungen.</li>
  <li>Die Texte der Dienstleistungen stehen unter <a href={href("/einstellungen/sitzungen/arten")}>Einstellungen → Sitzungen → Dienstleistungen</a>.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<Variables />
<form class="card form" onsubmit={submit} novalidate>
  <fieldset><legend>Honorar</legend>
    <Field label="Standardhonorar pro Einheit (€)" id="c-fee" error={errors.default_fee}
      help={[term("Gilt für alle Klient:innen ohne eigenes Honorar."), "Auch für künftige Rechnungen.", "Ein Honorar bei der Sitzungsdauer geht vor."].map(String)}>
      <input id="c-fee" type="text" inputmode="decimal" bind:value={fee} autocomplete="off" onblur={() => { const m = parseMoney(fee); if (m) fee = formatMoney(m); }}></Field>
  </fieldset>
  <fieldset><legend>Bankverbindung</legend>
    <Field label="Kontoinhaber:in" id="p-holder"><input id="p-holder" type="text" bind:value={f.account_holder} maxlength="200" autocomplete="off"></Field>
    <div class="inline-fields">
      <Field label="IBAN" id="p-iban"><input id="p-iban" type="text" bind:value={f.iban} maxlength="40" autocomplete="off" autocapitalize="characters"></Field>
      <Field label="BIC" id="p-bic"><input id="p-bic" type="text" bind:value={f.bic} maxlength="20" autocomplete="off" autocapitalize="characters"></Field>
    </div>
  </fieldset>
  <fieldset><legend>Schrift und Texte</legend>
  <Field label="Schrift" id="r-font" help="Schrift des ganzen Rechnungs-PDFs (die Vorschau einer Rechnung zeigt sie). Gilt für neue Rechnungen und Entwürfe; abgeschlossene bleiben, wie sie sind.">
    <select id="r-font" bind:value={f.invoice_font}>{#each p.fonts ?? [p.invoice_font] as font (font)}<option value={font}>{font}{font === (p.fonts ?? [])[0] ? " (Standard)" : ""}</option>{/each}</select></Field>
  <Field label="Zahlungstext (Überweisung)" id="r-transfer" error={errors.text_transfer} help={RICH}><input id="r-transfer" type="text" bind:value={f.text_transfer} maxlength="300" autocomplete="off"></Field>
  <Field label="Zahlungstext (bar)" id="r-cash" error={errors.text_cash} help={RICH}><input id="r-cash" type="text" bind:value={f.text_cash} maxlength="300" autocomplete="off"></Field>
  <Field label="Zusatztext auf Rechnungen" id="r-text" error={errors.invoice_text} help={"Steht unter dem Zahlungstext. Variablen wie ${faellig} und <b>fett</b>, <i>kursiv</i>, <u>unterstrichen</u> sind möglich."}>
    <textarea id="r-text" rows="3" bind:value={f.invoice_text}></textarea></Field>
  </fieldset>
  <fieldset><legend>Zahlungsziel</legend>
  <Field label="Zahlungsziel (Tage)" id="r-term" error={errors.payment_term_days} help="Neue Rechnungen per Überweisung sind so viele Tage nach dem Rechnungsdatum fällig. 0 = kein Fälligkeitsdatum.">
    <input id="r-term" type="number" min="0" max="365" step="1" inputmode="numeric" bind:value={f.payment_term_days}></Field>
  <Field label="Anzeige des Zahlungsziels auf der Rechnung" id="r-due-mode" help="Das Fälligkeitsdatum bleibt im Hintergrund erhalten, um überfällige Rechnungen zu erkennen.">
    <select id="r-due-mode" bind:value={f.due_date_mode}>
      <option value="date">Zahlungsziel auf der Rechnung anzeigen („Zahlbar bis: …“)</option>
      <option value="text">Eigenen Text auf der Rechnung anzeigen</option>
      <option value="none">Nichts auf der Rechnung anzeigen</option>
    </select>
  </Field>
  {#if f.due_date_mode === "text"}
    <Field label="Eigener Text zum Zahlungsziel" id="r-due-text" error={errors.due_date_text} help={RICH}>
      <input id="r-due-text" type="text" bind:value={f.due_date_text} maxlength="300" autocomplete="off" placeholder="z. B. Zahlbar prompt nach Erhalt ohne Abzug">
    </Field>
  {/if}
  </fieldset>
  <fieldset><legend>Auf der Rechnung angeben</legend>
  <Field label="QR-Code für die Überweisung" check help={f.iban.trim() && f.account_holder.trim() ? "Rechnungen per Überweisung bekommen einen QR-Code (EPC/„GiroCode“) mit IBAN, Betrag und Rechnungsnummer: Banking-Apps füllen die Überweisung damit aus. Gilt für neue Rechnungen und Entwürfe." : "Dafür oben unter „Bankverbindung“ Kontoinhaber:in und IBAN eintragen."}>
    <input type="checkbox" bind:checked={f.invoice_qr}></Field>
  <Field label="Diagnose" check help={term("Standard der Praxis; pro Klient:in und pro Rechnung änderbar.")}>
    <input type="checkbox" bind:checked={f.show_diagnosis}></Field>
  </fieldset>
  <fieldset><legend>Passwörter der Rechnungs-PDFs</legend>
    <Field label="Vorlage für Rechnungs-Passwörter" id="c-pw" error={errors.invoice_password_pattern}
      help={["Leer = zufälliges Passwort (am sichersten).", "Sonst z. B. ${initialen}${geburtsjahr} oder ${woerter}.", `Variablen: ${PASSWORD_VARIABLES.map((v) => `\${${v[0]}}`).join(", ")}`, term("Gilt für neue Klient:innen und leer gelassene Passwörter."), "Fehlt ein Wert, wird zufällig erzeugt."]}>
      <input id="c-pw" type="text" bind:value={pattern} maxlength="100" autocomplete="off" autocapitalize="off"></Field>
  </fieldset>
  <fieldset><legend>Umsatzsteuer</legend>
  <Field label="UID-Nummer" id="r-uid" help="Steht auf Rechnungen mit Umsatzsteuer."><input id="r-uid" type="text" bind:value={f.uid} maxlength="20" autocomplete="off"></Field>
  <Field label="USt-Hinweis" id="r-vat" error={errors.vat_note} help={RICH}><input id="r-vat" type="text" bind:value={f.vat_note} maxlength="300" autocomplete="off"></Field>
  </fieldset>
  <fieldset><legend>Mahnwesen</legend>
  <div class="inline-fields">
    <Field label="Mahnfrist (Tage)" id="r-rem-days" error={errors.reminder_term_days} help="Neue Zahlungsfrist ab Mahndatum (1 bis 90 Tage, Standard 14).">
      <input id="r-rem-days" class="num" type="number" min="1" max="90" step="1" inputmode="numeric" bind:value={f.reminder_term_days}></Field>
    <Field label="Mahngebühr (€)" id="r-rem-fee" error={errors.reminder_fee} help="Standard-Mahnspesen (pro Mahnung änderbar; 0,00 = keine Gebühr).">
      <input id="r-rem-fee" class="num" type="text" inputmode="decimal" bind:value={reminderFee} autocomplete="off" onblur={() => { const m = parseMoney(reminderFee || "0"); if (m) reminderFee = formatMoney(m); }}></Field>
  </div>
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button></div>
</form>
