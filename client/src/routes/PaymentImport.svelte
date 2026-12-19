<script lang="ts">
  // Payment import (Stefan 2026-12-09): copy the Verwendungszweck column (or a whole table) from the bank export, see
  // which open invoice each line pays, tick, import. Only the paid dates are saved; the pasted text is never kept.
  import type { PaymentPreview, PaymentRow } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { formatMoney } from "../lib/format";
  import { href } from "../lib/router.svelte";
  import { core, errorText, term, toast } from "../lib/state.svelte";
  import DateInput from "../lib/components/DateInput.svelte";

  const SHOW = 200;
  let text = $state("");
  let fileName = $state("");
  let preview = $state<PaymentPreview | null>(null);
  let busy = $state(false);
  let error = $state("");
  let showAll = $state(false);
  // Per line: ticked and the paid date (editable); kept by line number across new previews of the same text.
  let ticked = $state<Record<number, boolean>>({});
  let dates = $state<Record<number, string>>({});
  let col = $state<{ column?: number; amount?: number; date?: number }>({});

  const STATUS: Record<string, string> = {
    match: "passt", differs: "Betrag weicht ab", paid: "schon bezahlt", several: "mehrere Nummern", double: "doppelt", not_found: "nicht gefunden",
  };
  const rows = $derived(preview ? (showAll ? preview.rows : preview.rows.slice(0, SHOW)) : []);
  const chosen = $derived(preview ? preview.rows.filter((r) => r.importable && ticked[r.line]) : []);
  const hasAmount = $derived(!!preview && preview.amount_column >= 0);
  const hasDate = $derived(!!preview && preview.date_column >= 0);
  const counts = $derived.by(() => {
    const c: Record<string, number> = {};
    for (const r of preview?.rows ?? []) c[r.status] = (c[r.status] ?? 0) + 1;
    return c;
  });
  const bad = $derived(chosen.some((r) => !dates[r.line]));

  async function check(keep = false): Promise<void> {
    if (!text.trim()) { error = "Bitte Zeilen einfügen oder eine Datei wählen."; preview = null; return; }
    busy = true; error = ""; showAll = false;
    if (!keep) col = {};
    try {
      const p = await core("payment_preview", { text, column: col.column, amount_column: col.amount, date_column: col.date });
      preview = p;
      ticked = {}; dates = {};
      for (const r of p.rows) { ticked[r.line] = r.checked; dates[r.line] = r.paid_on; }
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  function pick(which: "column" | "amount" | "date", value: string): void {
    col = { ...col, [which]: Number(value) };
    if (!preview) return;
    col = { column: preview.column, amount: preview.amount_column, date: preview.date_column, ...col };
    void check(true);
  }

  async function readFile(input: HTMLInputElement): Promise<void> {
    const file = input.files?.[0];
    if (!file) return;
    if (file.size > 10 * 1024 * 1024) { error = "Die Datei ist größer als 10 MB."; return; }
    const bytes = await file.arrayBuffer();
    try { text = new TextDecoder("utf-8", { fatal: true }).decode(bytes); } catch { text = new TextDecoder("windows-1252").decode(bytes); }
    fileName = file.name;
    input.value = "";
    await check();
  }

  const note = (r: PaymentRow) => (r.status === "differs" ? `${r.message}` : r.message);

  async function run(): Promise<void> {
    if (!chosen.length || bad || busy) return;
    const odd = chosen.filter((r) => r.status === "differs").length;
    const lines = [`${chosen.length} Rechnung(en) werden als bezahlt eingetragen.`, odd ? `${odd} davon mit abweichendem Betrag.` : "", "Rückgängig: bei der Rechnung „Als unbezahlt markieren“."].filter(Boolean);
    if (!(await ask("Zahlungen übernehmen?", "Als bezahlt eintragen", false, lines))) return;
    busy = true; error = "";
    try {
      const r = await core("payment_run", { rows: chosen.map((x) => ({ id: x.invoice_id as string, paid_on: dates[x.line] })) });
      toast(`${r.paid} Rechnung(en) als bezahlt eingetragen.`);
      preview = null; text = ""; fileName = "";
    } catch (e) {
      error = errorText(e);
      await check(true);
    } finally {
      busy = false;
    }
  }
</script>

<div class="row"><h1>Zahlungen importieren</h1><span><a href={href("/rechnungen")}>← Zu den Rechnungen</a></span></div>
<ul class="explain muted">
  <li>Aus dem Bankexport die Spalte „Verwendungszweck“ kopieren und unten einfügen, eine Zeile je Buchung.</li>
  <li>Auch eine ganze Tabelle (Tabulator, Strichpunkt oder Komma) oder CSV-Datei geht; Verwendungszweck, Betrag und Buchungsdatum werden an den Überschriften erkannt und lassen sich unten ändern.</li>
  <li>easyPrax sucht in jeder Zeile die Rechnungsnummer (7 Ziffern, z. B. 2026017); der QR-Code der Rechnung schreibt sie in den Verwendungszweck.</li>
  <li>Nur offene, abgeschlossene Überweisungsrechnungen werden zugeordnet.</li>
  <li>Zeilen mit passendem Betrag sind angehakt; bei abweichendem Betrag hakt man selbst an.</li>
  <li>„Bezahlt am“ ist das Buchungsdatum (ohne Datum: heute) und lässt sich ändern.</li>
  <li>Der eingefügte Text wird nicht gespeichert, nur der Zahlungseingang der Rechnungen. Alles geschieht auf diesem Gerät.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="card form wide">
  <div class="field">
    <label for="pay-text">Zeilen einfügen</label>
    <textarea id="pay-text" rows="7" bind:value={text} placeholder="Rechnung 2026017&#10;Honorar RE2026018, vielen Dank" spellcheck="false"></textarea>
  </div>
  <div class="field">
    <label for="pay-file">oder CSV-Datei</label>
    <input id="pay-file" type="file" accept=".csv,.txt,.tsv,text/csv,text/plain" onchange={(e) => readFile(e.currentTarget)}>
    {#if fileName}<small>Gelesen: {fileName}</small>{/if}
  </div>
  <div class="actions"><button type="button" class="btn secondary" class:busy disabled={busy} onclick={() => check()}>Vorschau</button></div>
</div>

{#if preview}
  {#each preview.problems as p (p)}<p class="msg error" role="alert">{p}</p>{/each}
  {#if preview.header.length > 1}
    <div class="card form wide">
      <div class="field"><label for="pay-col">Spalte mit dem Verwendungszweck</label>
        <select id="pay-col" value={String(preview.column)} disabled={busy} onchange={(e) => pick("column", e.currentTarget.value)}>
          {#each preview.header as h, i (i)}<option value={String(i)}>{h || `Spalte ${i + 1}`}</option>{/each}
        </select></div>
      <div class="field"><label for="pay-amount">Spalte mit dem Betrag</label>
        <select id="pay-amount" value={String(preview.amount_column)} disabled={busy} onchange={(e) => pick("amount", e.currentTarget.value)}>
          <option value="-1">– keine –</option>
          {#each preview.header as h, i (i)}<option value={String(i)}>{h || `Spalte ${i + 1}`}</option>{/each}
        </select></div>
      <div class="field"><label for="pay-date">Spalte mit dem Buchungsdatum</label>
        <select id="pay-date" value={String(preview.date_column)} disabled={busy} onchange={(e) => pick("date", e.currentTarget.value)}>
          <option value="-1">– keine –</option>
          {#each preview.header as h, i (i)}<option value={String(i)}>{h || `Spalte ${i + 1}`}</option>{/each}
        </select></div>
    </div>
  {/if}
  {#if preview.rows.length}
    <div class="row"><h2 class="gap">Vorschau</h2>
      <span class="muted">{chosen.length} angehakt · {counts.match ?? 0} passen{#if counts.differs}{" "}· <strong class="warn">{counts.differs} mit abweichendem Betrag</strong>{/if}{#if counts.paid}{" "}· {counts.paid} schon bezahlt{/if}{#if counts.several || counts.double || counts.not_found}{" "}· <strong class="err">{(counts.several ?? 0) + (counts.double ?? 0) + (counts.not_found ?? 0)} ohne Zuordnung</strong>{/if}</span></div>
    <div class="card scroll">
      <table class="reflow import-preview" id="pay-table">
        <thead><tr><th><span class="sr-only">Übernehmen</span></th><th class="num">Zeile</th><th>Verwendungszweck</th><th class="num">Rechnung Nr.</th><th>{term("Klient:in")}</th><th class="num">Betrag Rechnung</th>{#if hasAmount}<th class="num">Betrag Buchung</th>{/if}<th>Bezahlt am</th><th>Prüfung</th></tr></thead>
        <tbody>
          {#each rows as r (r.line)}
            <tr class:bad={!r.importable}>
              <td><input type="checkbox" aria-label="Zeile {r.line} übernehmen" disabled={!r.importable || busy} bind:checked={ticked[r.line]}></td>
              <td class="num" data-label="Zeile">{r.line}</td>
              <td class="wrap" data-label="Verwendungszweck">{r.text}</td>
              <td class="num" data-label="Rechnung Nr.">{r.number ?? ""}</td>
              <td class="wrap" data-label={term("Klient:in")}>{r.client}</td>
              <td class="num" data-label="Betrag Rechnung">{r.amount ? formatMoney(r.amount) : ""}</td>
              {#if hasAmount}<td class="num" data-label="Betrag Buchung">{r.booked_amount ? formatMoney(r.booked_amount) : ""}</td>{/if}
              <td data-label="Bezahlt am">{#if r.importable}<DateInput id="pay-date-{r.line}" bind:value={dates[r.line]} max={new Date().toISOString().slice(0, 10)} />{/if}</td>
              <td class="wrap" data-label="Prüfung">
                {#if r.status === "match"}<span class="ok">{STATUS.match}</span>
                {:else if r.status === "differs"}<span class="warn">{note(r)}</span>
                {:else if r.status === "paid"}<span class="muted">{r.message}</span>
                {:else}<span class="err">{r.message}</span>{/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if preview.rows.length > SHOW && !showAll}
        <p class="muted">Die ersten {SHOW} von {preview.rows.length} Zeilen werden gezeigt. <button type="button" class="btn secondary small" onclick={() => (showAll = true)}>Alle anzeigen</button></p>
      {/if}
    </div>
    <div class="actions gap">
      <button type="button" class="btn" class:busy disabled={!chosen.length || bad || busy} onclick={run}>{chosen.length} Zahlung(en) eintragen</button>
      {#if !chosen.length}<span class="muted">Keine Zeile angehakt.</span>{:else if bad}<span class="muted">Bei einer Zeile fehlt das Datum.</span>{/if}
    </div>
  {/if}
{/if}
