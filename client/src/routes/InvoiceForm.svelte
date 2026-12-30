<script lang="ts">
  // A draft. One dropdown of the sessions without an invoice (the client follows from the session); without a session
  // a client picker. The invoice is self-contained (Stefan 2026-12-08): "Dienstleistung auf Rechnung", "Zusatztext auf
  // Rechnung" and the print switches are prefilled from the session's Dienstleistung when the session is picked or
  // changed, then only the invoice's own values count. The print layout (Psychotherapie / Erstgespräch /
  // Ausfallhonorar) is set by the core with the session and not edited here. The amount follows the core's defaults
  // (fee × units) until the user types one.
  import type { Client, Invoice, InvoiceDefaults, InvoiceKind, PaymentMethod, Session } from "../lib/api";
  import { euro, formatDate, formatMoney, parseMoney, today } from "../lib/format";
  import { go, href } from "../lib/router.svelte";
  import { core, errorText, list, load, save, term, toast } from "../lib/state.svelte";
  import { PAYMENT_METHODS } from "../lib/texts";
  import { formatUnits, parseUnits } from "../lib/units";
  import Field from "../lib/components/Field.svelte";
  import ClientSelect from "../lib/components/ClientSelect.svelte";
  import Icon from "../lib/components/Icon.svelte";

  // Number of an imported invoice being edited (it stays final), else null.
  let imported = $state<number | null>(null);
  // Number of a final invoice being edited: saving makes a new version with its own PDF (`invoice_edit`), else null.
  let revising = $state<number | null>(null);
  let sessionDate = $state(""); // its session, only shown
  // `embedded`: the draft's own page (InvoiceDetail) shows the form in a column beside the PDF preview. Edits are
  // saved by themselves a moment after a field changed (and by "Speichern"); `onsaved` refreshes the preview.
  let { id = "", clientId = "", embedded = false, onsaved }: { id?: string; clientId?: string; embedded?: boolean; onsaved?: () => void | Promise<void> } = $props();

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});
  let clients = $state<Client[]>([]);
  let names = $state<Map<string, string>>(new Map());
  // svelte-ignore state_referenced_locally (the page is created anew for every route)
  let client = $state(clientId);
  let date = $state(today());
  // Print layout, set by the core from the session; kept for the amount of an invoice without session. Never edited.
  let kind = $state<InvoiceKind>("T");
  // Sessions without a live invoice (this invoice's own stays selectable), newest first.
  let session = $state("");
  let sessions = $state<Session[]>([]);
  // Typed as text: up to two decimals with a comma ("1,5", "1,25").
  let units = $state("1");
  let amount = $state("");
  let vatRate = $state("0");
  let method = $state<PaymentMethod>("U");
  let dueOn = $state("");
  let service = $state("");
  let extraText = $state("");
  let printDiagnosis = $state(false);
  let printSvnr = $state(true);
  let printAddress = $state(true);
  let remarks = $state("");
  let timer: ReturnType<typeof setTimeout> | undefined;
  let touched = false; // the user typed an amount: it is no longer overwritten
  let ticket = 0;

  /** The typed units if valid (0,01–999,99, at most two decimals), else null. */
  const unitsValue = (): number | null => {
    const u = parseUnits(units);
    return u !== null && !Number.isNaN(u) && u >= 0.01 && u <= 999.99 ? u : null;
  };
  const formatVat = (tenths: number): string => {
    const t = Math.max(0, Math.round(tenths || 0));
    return t % 10 === 0 ? String(t / 10) : (t / 10).toFixed(1).replace(".", ",");
  };
  const parseVat = (input: string): number | null => {
    const s = input.trim().replace(",", ".");
    if (!s) return 0;
    if (!/^\d+(\.\d)?$/.test(s)) return null;
    const tenths = Math.round(Number(s) * 10);
    return tenths >= 0 && tenths <= 990 ? tenths : null;
  };
  const vatTenths = $derived(parseVat(vatRate));
  const vatPreview = $derived.by(() => {
    if (!vatTenths || vatTenths <= 0) return null;
    const m = amount.trim() ? parseMoney(amount) : null;
    if (!m || m.startsWith("-")) return null;
    const gross = Math.round(Number(m) * 100);
    const denom = 1000 + vatTenths;
    const net = Math.floor((2 * gross * 1000 + denom) / (2 * denom));
    const vat = gross - net;
    return { net: (net / 100).toFixed(2), vat: (vat / 100).toFixed(2), gross: (gross / 100).toFixed(2) };
  });
  const sessionText = (s: Session) =>
    [s.nr ? `Nr. ${s.nr}` : s.kind_key ?? "", formatDate(s.date), names.get(s.client_id) ?? ""].filter(Boolean).join(" · ");

  async function loadSessions(): Promise<void> {
    const [all, invoices] = await Promise.all([list("session"), list("invoice")]);
    const taken = new Set(invoices.filter((i) => i.id !== id && i.session_id).map((i) => i.session_id));
    sessions = all.filter((s) => !taken.has(s.id)).sort((a, b) => (a.date < b.date ? 1 : a.date > b.date ? -1 : 0));
  }

  /** What the core's defaults need: the session (it decides kind, texts and, when `sessionUnits`, the units) or the kind. */
  const defaultsArgs = (sessionUnits = false) => ({
    client_id: client, ...(session ? { session_id: session } : { kind }), ...(session && sessionUnits ? {} : { units: unitsValue() ?? 1 }),
  });

  /** Takes the texts and print switches over from the defaults (the session's Dienstleistung). */
  function takeTexts(d: InvoiceDefaults): void {
    service = d.service; extraText = d.extra_text;
    printDiagnosis = d.print_diagnosis; printSvnr = d.print_svnr; printAddress = d.print_address;
    vatRate = formatVat(d.vat_rate ?? 0);
  }

  /** Asks the core what this invoice would get. "session": a session was picked (kind, units, texts; client data
   *  too when the client changed); "client": a client was picked without a session; "units": the amount only. */
  async function prefill(why: "session" | "client" | "units", clientChanged = false): Promise<void> {
    if (!client) return;
    const mine = ++ticket;
    try {
      const d = await core("invoice_defaults", defaultsArgs(why === "session"));
      if (mine !== ticket) return;
      if (why === "session" && session) {
        // the invoice's date is the session's date (Stefan 2026-12-08), the due date follows it
        units = formatUnits(d.units); kind = d.kind; date = d.date; takeTexts(d);
        if (method === "U") dueOn = d.due_on ?? "";
      }
      if (why === "client") takeTexts(d);
      if (!touched) amount = formatMoney(d.amount);
      if (why === "client" || clientChanged) { method = d.payment_method; dueOn = d.due_on ?? ""; }
      if (mine === ticket) schedule();
    } catch (e) {
      if (mine === ticket) error = errorText(e);
    }
  }

  function pickSession(): void {
    if (!session) return; // "keine Sitzung": everything stays, the client picker shows
    const s = sessions.find((x) => x.id === session);
    const changed = !!s && s.client_id !== client;
    if (s) client = s.client_id;
    void prefill("session", changed);
  }

  async function loadAll(): Promise<void> {
    try {
      const all = await list("client");
      names = new Map(all.map((c) => [c.id, `${c.last_name} ${c.first_name}`.trim()]));
      if (id) {
        const i = await load("invoice", id);
        if (i.anonymized || (i.locked && !i.imported && i.sent_at)) { go(`/rechnungen/${id}`, true); return; }
        imported = i.imported ? i.number : null;
        revising = i.locked && !i.imported ? i.number : null;
        clients = all;
        client = i.client_id; date = i.date; kind = i.kind; units = formatUnits(i.units); amount = formatMoney(i.amount); method = i.payment_method;
        dueOn = i.due_on ?? ""; remarks = i.remarks; session = i.session_id ?? "";
        if (revising) sessionDate = session ? (await load("session", session)).date : "";
        else if (!imported) await loadSessions();
        const d = await core("invoice_defaults", { ...defaultsArgs(), units: i.units });
        touched = d.amount !== i.amount;
        if (i.service == null) takeTexts(d); // older invoice: start from what it printed with
        else {
          service = i.service; extraText = i.extra_text ?? "";
          printDiagnosis = !!i.print_diagnosis; printSvnr = i.print_svnr !== false; printAddress = i.print_address !== false;
        }
        vatRate = formatVat(i.vat_rate ?? 0);
      } else {
        clients = all.filter((c) => !c.closed);
        await loadSessions();
        if (client) await prefill("client");
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  /** Embedded form: saves a moment after the last change. */
  function schedule(): void {
    if (!embedded || loading) return;
    clearTimeout(timer);
    timer = setTimeout(() => void persist(true), 600);
  }

  const submit = (ev: SubmitEvent): Promise<void> => { ev.preventDefault(); clearTimeout(timer); return persist(false); };

  async function persist(quiet: boolean): Promise<void> {
    if (busy) { if (quiet) schedule(); return; }
    const e: Record<string, string> = {};
    if (!client) e.client = "Dieses Feld ist zwingend erforderlich.";
    if (!date) e.date = "Dieses Feld ist zwingend erforderlich.";
    const u = unitsValue();
    if (u === null) e.units = "Bitte eine Zahl von 0,01 bis 999,99 eingeben, z. B. 1 oder 1,5.";
    const value = amount.trim() ? parseMoney(amount) : "";
    if (value === null || value.startsWith("-")) e.amount = "Bitte einen Betrag eingeben, z. B. 90,00.";
    const vRate = parseVat(vatRate);
    if (vRate === null) e.vat_rate = "Bitte 0 bis 99 % eingeben (höchstens eine Nachkommastelle).";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      const fields: Partial<Invoice> = {
        client_id: client, date, units: u!, payment_method: method, due_on: method === "U" ? dueOn || null : null, remarks: remarks.trim(),
        vat_rate: vRate!,
        service: service.trim(), extra_text: extraText.trim(), print_diagnosis: printDiagnosis, print_svnr: printSvnr, print_address: printAddress,
      };
      if (!imported && !revising) {
        fields.session_id = session || null;
        if (!session) fields.kind = kind; // with a session the core takes the kind from it
      }
      if (value) fields.amount = value;
      else fields.amount = (await core("invoice_defaults", { ...defaultsArgs(), units: u! })).amount; // empty = fee × units
      if (revising) {
        await core("invoice_edit", { id, fields });
        toast("Neue Fassung gespeichert.");
        go(`/rechnungen/${id}`, true);
        return;
      }
      const saved = await save("invoice", fields, id || undefined);
      if (embedded) {
        if (!quiet) toast("Entwurf gespeichert.");
        error = "";
        await onsaved?.();
      } else {
        toast(imported ? "Gespeichert." : "Entwurf gespeichert.");
        go(`/rechnungen/${saved.id}`);
      }
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

{#if !embedded}<h1>{revising ? `Rechnung ${revising} bearbeiten` : imported ? `Importierte Rechnung ${imported} bearbeiten` : id ? "Rechnung bearbeiten" : "Neue Rechnung"}</h1>{/if}
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if revising}
  <ul class="explain">
    <li>Ausgedruckte oder gespeicherte Exemplare der bisherigen Fassung bitte vernichten.</li>
    <li>Speichern erstellt ein neues PDF, auch mit den heutigen Stammdaten (Name, Adresse, SVNR).</li>
    <li>Das bisherige PDF bleibt auf der Rechnung unter „Frühere Fassungen“.</li>
    <li>Nummer, {term("Klient:in")}, Sitzung und Jahr bleiben.</li>
  </ul>{/if}
{#if !id}
  <ul class="explain">
    <li>Normalerweise entsteht eine Rechnung aus ihrer Sitzung („Rechnung erstellen“ in der Sitzung).</li>
    <li>Hier lässt sich eine Sitzung ohne Rechnung wählen oder, ohne Sitzung, {term("eine Klientin / ein Klient")}.</li>
    <li>Datum, Einheiten, Dienstleistung, Zusatztext und Druckeinstellungen kommen aus der Sitzung.</li>
    <li>Danach lässt sich alles frei ändern.</li>
  </ul>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else}
  <form class="card form wide" class:embedded onsubmit={submit} onchange={schedule} novalidate>
    <fieldset><legend>Sitzung</legend>
      {#if revising}
        {#if sessionDate}<div class="field"><span class="label">Sitzung</span><p class="readonly">{formatDate(sessionDate)}</p></div>{/if}
      {:else if !imported}
        <Field label="Sitzung" id="i-session" help="Sitzungen ohne Rechnung. Wählen übernimmt Dienstleistung, Einheiten und Druckeinstellungen der Sitzung.">
          <select id="i-session" bind:value={session} onchange={pickSession}><option value="">– keine Sitzung –</option>
            {#each sessions as s (s.id)}<option value={s.id}>{sessionText(s)}</option>{/each}</select>
        </Field>
      {/if}
      {#if session || revising}
        <div class="field"><span class="label">{term("Klient:in")}</span><p class="readonly">{names.get(client) ?? "–"}</p></div>
      {:else}
        <Field label={term("Klient:in")} id="i-client" error={errors.client}>
          <ClientSelect id="i-client" bind:value={client} {clients} onchange={() => prefill("client")} />
        </Field>
      {/if}
    </fieldset>
    <fieldset><legend>Leistung</legend>
      <Field label="Datum" id="i-date" error={errors.date}><input id="i-date" type="date" bind:value={date}></Field>
      <div class="inline-fields">
        <Field label="Einheiten" id="i-units" error={errors.units}><input id="i-units" class="num" type="text" inputmode="decimal" autocomplete="off" bind:value={units}
          oninput={() => prefill("units")} onblur={() => { const v = unitsValue(); if (v !== null) units = formatUnits(v); }}></Field>
        <Field label="Betrag (€)" id="i-amount" error={errors.amount} help="Leer lassen = Standardbetrag (Dienstleistung bzw. Honorar × Einheiten).">
          <input id="i-amount" class="num" type="text" inputmode="decimal" bind:value={amount} autocomplete="off" oninput={() => (touched = amount.trim() !== "")}
            onblur={() => { const m = parseMoney(amount); if (m) amount = formatMoney(m); }}></Field>
        <Field label="USt-Satz (%)" id="i-vat" error={errors.vat_rate} help="0 = steuerbefreit (z. B. 0, 10 oder 20).">
          <input id="i-vat" class="num" type="text" inputmode="decimal" bind:value={vatRate} maxlength="5" autocomplete="off"
            onblur={() => { const v = parseVat(vatRate); if (v !== null) vatRate = formatVat(v); }}></Field>
      </div>
      {#if vatPreview}
        <p class="vat-preview muted">Netto <strong>{euro(vatPreview.net)}</strong> · USt ({formatVat(vatTenths!)} %) <strong>{euro(vatPreview.vat)}</strong> · Brutto <strong>{euro(vatPreview.gross)}</strong></p>
      {/if}
    </fieldset>
    <fieldset><legend>Zahlung</legend>
      <div class="inline-fields">
        <Field label="Zahlungsart" id="i-method">
          <select id="i-method" bind:value={method}>{#each Object.entries(PAYMENT_METHODS) as [k, label] (k)}<option value={k}>{label}</option>{/each}</select>
        </Field>
        {#if method === "U"}
          <Field label="Fällig am" id="i-due" help="Leer lassen = Datum + Zahlungsziel der Praxis."><input id="i-due" type="date" bind:value={dueOn}></Field>
        {/if}
      </div>
    </fieldset>
    <fieldset><legend>Rechnungstext</legend>
      <Field label="Dienstleistung auf Rechnung" id="i-service" help="Steht in der Spalte „Dienstleistung“, mehrere Zeilen möglich. Leer = Standardtext.">
        <textarea id="i-service" rows="2" bind:value={service} maxlength="500"></textarea></Field>
      <Field label="Zusatztext auf Rechnung" id="i-extra" help={"Eigener Absatz unter der Methode; Variablen wie ${anrede} und <b>fett</b>, <i>kursiv</i>, <u>unterstrichen</u>."}>
        <textarea id="i-extra" rows="3" bind:value={extraText} maxlength="2000"></textarea></Field>
    </fieldset>
    <fieldset><legend>Auf der Rechnung angeben</legend>
      <div class="inline-fields checks">
        <Field label="Diagnose" check><input id="i-print-diag" type="checkbox" bind:checked={printDiagnosis}></Field>
        <Field label="SVNR" check><input id="i-print-svnr" type="checkbox" bind:checked={printSvnr}></Field>
        <Field label="Adresse" check><input id="i-print-address" type="checkbox" bind:checked={printAddress}></Field>
      </div>
      <small class="fhelp">{term("Der Name der Klientin / des Klienten steht immer auf der Rechnung.")}</small>
    </fieldset>
    <fieldset><legend>Bemerkungen</legend>
      <Field label="Bemerkungen" id="i-remarks" help="Nur intern, nicht auf der Rechnung."><input id="i-remarks" type="text" bind:value={remarks} maxlength="300" autocomplete="off"></Field>
    </fieldset>
    <div class="actions"><button class="btn" class:busy disabled={busy}><Icon name="save" size={16} /> {revising ? "Neue Fassung speichern" : "Speichern"}</button>
      {#if !embedded}<a href={href(id ? `/rechnungen/${id}` : "/rechnungen")} class="btn secondary"><Icon name="x" size={16} /> Abbrechen</a>{/if}</div>
  </form>
  {#if embedded}<ul class="explain muted"><li>Änderungen werden gespeichert, die Vorschau aktualisiert sich.</li></ul>
  {:else if revising}<p class="muted">„Bezahlt“ wird auf der Rechnung selbst gesetzt.</p>
  {:else if imported}<p class="muted">Eine importierte Rechnung behält ihre Nummer und bleibt abgeschlossen; „bezahlt“ wird auf der Rechnung selbst gesetzt.</p>
  {:else}<p class="muted">Die Rechnung bleibt ein Entwurf, bis sie verschickt oder ohne E-Mail abgeschlossen wird; erst dann bekommt sie ihre Nummer.</p>{/if}
{/if}

<style>
  fieldset { border: 1px solid var(--line); border-radius: 10px; padding: 8px 16px 4px; margin: 0 0 16px; min-width: 0; }
  legend { font-weight: 700; color: var(--accent); padding: 0 6px; }
  .readonly { margin: 0; }
  .label { display: block; font-weight: 600; margin-bottom: 4px; }
  .checks :global(.field) { flex: 0 1 auto; }
  input.num { text-align: right; }
  fieldset > .fhelp { display: block; margin-bottom: 10px; }
  .vat-preview { margin: 0 0 10px; font-size: .92rem; font-variant-numeric: tabular-nums; }
  .embedded { margin-bottom: 8px; }
  .embedded :global(.inline-fields) { flex-wrap: wrap; }
</style>
