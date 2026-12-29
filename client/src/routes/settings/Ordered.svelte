<script lang="ts">
  // Session fields (headings of the note boxes) and session kinds ("Dienstleistungen" in the UI): add, rename, reorder, delete.
  import type { SessionField, SessionKind } from "../../lib/api";
  import { formatMoney, parseMoney } from "../../lib/format";
  import { rowSignature } from "../../lib/ordered";
  import Hint from "../../lib/components/Hint.svelte";
  import Icon from "../../lib/components/Icon.svelte";
  import { ask } from "../../lib/confirm.svelte";
  import { errorText, list, remove, save, term, toast } from "../../lib/state.svelte";

  let { type }: { type: "session_field" | "session_kind" } = $props();
  // The kind's stored "Abrechnung als" (invoice_kind) is neither shown nor sent any more (0.2.2: invoices stand alone).
  interface Row {
    id: string; text: string; title: string; sit: boolean; counts: boolean; diag: boolean; key: string;
    invoice_text: string; vat: string; fee: string; was: string;
    pub?: boolean; req?: boolean; nrows?: number;
    fieldType?: "text" | "select"; optionsText?: string;
  }

  function parseOptions(text: string): string[] {
    const out: string[] = [];
    const seen = new Set<string>();
    for (const line of text.split(/\r?\n/)) {
      const t = line.trim();
      if (t && !seen.has(t)) {
        seen.add(t);
        out.push(t);
      }
    }
    return out;
  }

  function formatVat(tenths: number): string {
    const t = Math.max(0, Math.round(tenths || 0));
    return t % 10 === 0 ? String(t / 10) : (t / 10).toFixed(1).replace(".", ",");
  }

  function parseVat(input: string): number | null {
    const s = input.trim().replace(",", ".");
    if (!s) return 0;
    if (!/^\d+(\.\d)?$/.test(s)) return null;
    const tenths = Math.round(Number(s) * 10);
    return tenths >= 0 && tenths <= 990 ? tenths : null;
  }

  const sig = (r: Omit<Row, "id" | "was">, position: number): string =>
    JSON.stringify([...JSON.parse(rowSignature(r, position)), r.vat.trim()]);

  // svelte-ignore state_referenced_locally (the page is created anew for every route)
  const isKind = type === "session_kind";
  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let rows = $state<Row[]>([]);
  let fresh = $state("");
  let freshCounts = $state(true);
  let freshTitle = $state("");
  let freshSit = $state(true);
  let freshKey = $state("");
  let freshText = $state("");
  let freshDiag = $state(false);
  let freshVat = $state("0");
  let freshFee = $state("");
  let freshPub = $state(false);
  let freshReq = $state(false);
  let freshFieldType = $state<"text" | "select">("text");
  let freshOptions = $state("");
  const TIP_SIT = term("Zählt als Sitzung für die Anzahl an Sitzungen, die diese:r Klient:in bereits hier war");
  const TIP_TREAT = "Zählt als Behandlung für die Krankenkassa, relevant für Antrag auf Kostenrückerstattung und ärztliche Bestätigung.";

  async function loadAll(): Promise<void> {
    try {
      const items = (await list(type)) as (SessionField | SessionKind)[];
      rows = items.map((x) => {
        const kind = isKind ? (x as SessionKind) : null;
        const text = kind ? kind.name : (x as SessionField).label;
        const title = kind?.label ?? "";
        const sit = kind ? kind.counts_session !== false : true;
        const counts = kind ? kind.counts : true;
        const key = "key" in x ? x.key ?? "" : "";
        const invoice_text = "invoice_text" in x ? x.invoice_text ?? "" : "";
        const diag = "invoice_diagnosis" in x ? !!x.invoice_diagnosis : false;
        const vat = kind ? formatVat(kind.vat_rate ?? 0) : "0";
        const fee = kind?.fee != null ? formatMoney(kind.fee) : "";
        const field = isKind ? null : (x as SessionField);
        const pub = !!field?.public, req = !!field?.required, nrows = field?.rows ?? 12;
        const fieldType: "text" | "select" = field?.field_type === "select" ? "select" : "text";
        const optionsText = (field?.options ?? []).join("\n");
        return {
          id: x.id, text, title, sit, counts, diag, key, invoice_text, vat, fee, pub, req, nrows, fieldType, optionsText,
          was: sig({ text, counts, key, invoice_text, diag, title, sit, vat, fee, pub, req, nrows, fieldType, optionsText }, x.position),
        };
      });
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  function fields(r: Row, position: number) {
    if (isKind) {
      const vat_rate = parseVat(r.vat);
      if (vat_rate === null) throw { code: "invalid", message: `USt-Satz von „${r.title || r.text}“: bitte 0 bis 99 % eingeben (höchstens eine Nachkommastelle).` };
      let fee: string | null = null;
      if (r.fee.trim()) {
        const parsed = parseMoney(r.fee);
        if (parsed === null || parsed.startsWith("-")) throw { code: "invalid", message: `Rechnungsbetrag von „${r.title || r.text}“: bitte einen Betrag ab 0 eingeben (oder leer lassen).` };
        fee = parsed;
      }
      return { name: r.text.trim(), label: r.title.trim(), counts_session: r.sit, counts: r.counts, invoice_diagnosis: r.diag, key: r.key.trim().toUpperCase(), invoice_text: r.invoice_text.trim(), vat_rate, fee, position };
    }
    const field_type: "text" | "select" = r.fieldType === "select" ? "select" : "text";
    const options = field_type === "select" ? parseOptions(r.optionsText ?? "") : [];
    return { label: r.text.trim(), position, public: !!r.pub, required: !!r.req, rows: Number(r.nrows) || 12, field_type, options };
  }

  function move(i: number, step: number): void {
    const j = i + step;
    if (j < 0 || j >= rows.length) return;
    [rows[i], rows[j]] = [rows[j], rows[i]];
  }

  async function run(fn: () => Promise<void>, done: string): Promise<void> {
    if (busy) return;
    busy = true; error = "";
    try {
      await fn();
      toast(done);
    } catch (e) {
      error = errorText(e);
    }
    await loadAll();
    busy = false;
  }

  const saveAll = () => run(async () => {
    if (rows.some((r) => !r.text.trim())) throw { code: "invalid", message: isKind ? "Jede Dienstleistung braucht einen Text für „Dienstleistung auf Rechnung“." : "Jedes Feld braucht eine Überschrift." };
    if (isKind) {
      const noKey = rows.find((r) => r.key.trim().length > 1); // empty: the core picks one
      if (noKey) throw { code: "invalid", message: `Kürzel von „${noKey.text}“: bitte genau einen Buchstaben eingeben.` };
      const keys = rows.map((r) => r.key.trim().toUpperCase()).filter(Boolean);
      const twice = keys.find((k, i) => keys.indexOf(k) !== i);
      if (twice) throw { code: "invalid", message: `Das Kürzel „${twice}“ ist zweimal vergeben.` };
    }
    // Keys may be swapped between two kinds: first free the changed ones (temporary keys), then write the real ones.
    const changedRows = rows.map((r, i) => [r, i] as const).filter(([r, i]) => sig(r, i + 1) !== r.was);
    if (isKind) {
      const used = new Set(rows.map((r) => r.key.trim().toUpperCase()));
      const spare = [..."0123456789ZYXWVUQ"].filter((c) => !used.has(c));
      for (const [n, [r]] of changedRows.entries()) if (spare[n] && JSON.parse(r.was)[2] !== r.key) await save(type, { key: spare[n] }, r.id);
    }
    for (const [r, i] of changedRows) await save(type, fields(r, i + 1), r.id);
  }, "Gespeichert.");

  const add = () => run(async () => {
    await save(type, fields({
      id: "", text: fresh, title: freshTitle, sit: freshSit, counts: freshCounts, diag: freshDiag, key: freshKey,
      invoice_text: freshText, vat: freshVat, fee: freshFee, was: "", pub: freshPub, req: freshReq,
      fieldType: freshFieldType, optionsText: freshOptions,
    }, rows.length + 1));
    freshPub = false; freshReq = false; freshFieldType = "text"; freshOptions = "";
    fresh = ""; freshTitle = ""; freshSit = true; freshCounts = true; freshDiag = false; freshKey = ""; freshText = ""; freshVat = "0"; freshFee = "";
  }, isKind ? "Dienstleistung angelegt." : "Sitzungsfeld angelegt.");

  async function del(r: Row): Promise<void> {
    const question = isKind
      ? `Dienstleistung „${r.title || r.text}“ löschen?`
      : `Sitzungsfeld „${r.text}“ löschen? Bereits geschriebene Texte bleiben in den Sitzungen erhalten.`;
    if (await ask(question, "Löschen", true)) await run(() => remove(type, r.id).then(() => {}), "Gelöscht.");
  }
</script>

{#if isKind}
  <Hint>
    <ul>
      <li>Jede Sitzung hat eine Dienstleistung.</li>
      <li>Die Einstellungen hier sind <strong>Vorgaben</strong>.</li>
      <li>„zählt als Sitzung“ und „zählt als Behandlung für die Krankenkassa“ gehen in jede neue Sitzung und sind dort änderbar.</li>
      <li>Alles ab „Diagnose auf Rechnung“ geht in eine neue Rechnung aus dieser Sitzung und ist dort änderbar.</li>
    </ul>
  </Hint>
{/if}
<ul class="explain muted">
  {#if isKind}
    <li>Das Kürzel ist ein Buchstabe pro Dienstleistung, z. B. P für Psychotherapie (leer = erster freier Buchstabe der Dienstleistung); der Datenimport erkennt die Dienstleistung auch daran.</li>
    <li>„Bezeichnung“ ist der kurze Name in Listen und Auswahlfeldern (leer = wie „Dienstleistung auf Rechnung“).</li>
    <li>„zählt als Sitzung“: zählt in der Liste der {term("Klient:innen")} bei „Sitzungen“ und „Einheiten“ (z. B. Ausfälle nicht).</li>
    <li>„zählt als Behandlung für die Krankenkassa“: zählt bei den Behandlungen (z. B. für bewilligte Kassensitzungen) und bestimmt den Beginn der Therapie.</li>
    <li>„Diagnose auf Rechnung“: Vorgabe für „Diagnose“ unter „Auf der Rechnung angeben“ (ICD-10-Diagnose der Person).</li>
    <li>„Betrag (€)“: optionaler fester Rechnungsbetrag für diese Dienstleistung (leer = Standardhonorar aus {term("Klient:in")}, Dauer oder Praxis).</li>
    <li>„USt (%)“: Vorgabe für den Umsatzsteuersatz neuer Rechnungen aus dieser Dienstleistung (0 = steuerbefreit).</li>
    <li>„Dienstleistung auf Rechnung“ steht in der Spalte „Dienstleistung“ der Rechnung; mehrere Zeilen sind möglich.</li>
    <li>„Zusatztext auf Rechnung“ steht als eigener Absatz unter der Psychotherapiemethode. Variablen wie {"${betrag}"} und &lt;b&gt;fett&lt;/b&gt; sind möglich.</li>
    <li>Eine Dienstleistung, die schon verwendet wird, lässt sich umbenennen, aber nicht löschen.</li>
  {:else}
    <li>Notiz- und Auswahlfelder für jede Sitzung: Überschrift, Typ und Reihenfolge.</li>
    <li>„Typ“: Text (freies Textfeld mit Formatierung) oder Auswahl (durchsuchbare Mehrfachauswahl mit vorgegebenen Einträgen, ein Eintrag pro Zeile).</li>
    <li>„öffentlich“: Das Feld kommt auch in die Sitzungsprotokolle mit „nur öffentliche Felder“. Bei {term("Klient:innen")} erstellt der Knopf „Sitzungsprotokolle“ ein PDF mit allen Sitzungsnotizen, wahlweise mit allen Feldern oder nur den öffentlichen (z. B. zur Weitergabe); nicht öffentliche Felder bleiben dann draußen.</li>
    <li>„Pflichtfeld“: Das Feld sollte in jeder Sitzung ausgefüllt sein. Speichern geht trotzdem; solange es leer ist, gilt die Sitzung als unvollständig dokumentiert (Spalte mit ✓ / ✗ und Filter in der Sitzungsliste, To-do im Dashboard).</li>
    <li>„Zeilen“: Höhe eines Textfelds in der Sitzung (3 bis 60, Standard 12).</li>
    <li>Beim Löschen eines Feldes bleiben bereits geschriebene Texte in den Sitzungen erhalten.</li>
  {/if}
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else}
  <div class="card form scroll full">
    <fieldset><legend>{isKind ? "Dienstleistungen" : "Sitzungsfelder"}</legend>
    <table class="fieldset">
      <thead><tr>
        {#if isKind}
          <th>Kürzel</th><th>Bezeichnung</th>
          <th class="narrow">zählt als Sitzung <span class="qmark" role="img" data-tip={TIP_SIT} aria-label={TIP_SIT}>?</span></th>
          <th class="narrow">zählt als Behandlung für die Krankenkassa <span class="qmark" role="img" data-tip={TIP_TREAT} aria-label={TIP_TREAT}>?</span></th>
          <th class="narrow">Diagnose auf Rechnung</th><th class="narrow num">Betrag (€)</th><th class="narrow num">USt (%)</th><th class="textcol">Dienstleistung auf Rechnung</th><th class="textcol">Zusatztext auf Rechnung</th>
        {:else}
          <th>Überschrift</th><th class="narrow">Typ</th><th class="optcol">Auswahloptionen (eine pro Zeile)</th><th class="narrow">öffentlich</th><th class="narrow">Pflichtfeld</th><th class="narrow">Zeilen</th>
        {/if}
        <th>Reihenfolge</th><th>Aktionen</th></tr></thead>
      <tbody>
        {#each rows as r, i (r.id)}
          <tr>
            {#if isKind}
              <td class="keycell"><input type="text" class="key" bind:value={r.key} maxlength="1" autocomplete="off" autocapitalize="characters" aria-label="Kürzel von {r.text}"></td>
              <td class="titlecell"><input type="text" bind:value={r.title} maxlength="60" autocomplete="off" aria-label="Bezeichnung von {r.text}"></td>
              <td class="center"><input type="checkbox" bind:checked={r.sit} aria-label="zählt als Sitzung"></td>
              <td class="center"><input type="checkbox" bind:checked={r.counts} aria-label="zählt als Behandlung für die Krankenkassa"></td>
              <td class="center"><input type="checkbox" bind:checked={r.diag} aria-label="Diagnose auf Rechnung bei {r.text}"></td>
              <td class="feecell"><input type="text" class="num feein" inputmode="decimal" bind:value={r.fee} maxlength="10" autocomplete="off" placeholder="–" aria-label="Rechnungsbetrag (€) für {r.text}"
                onblur={() => { const m = r.fee.trim() ? parseMoney(r.fee) : null; if (m && !m.startsWith("-")) r.fee = formatMoney(m); }}></td>
              <td class="vatcell"><input type="text" class="num vatin" inputmode="decimal" bind:value={r.vat} maxlength="5" autocomplete="off" aria-label="USt-Satz (%) für {r.text}"
                onblur={() => { const v = parseVat(r.vat); if (v !== null) r.vat = formatVat(v); }}></td>
              <td class="textcol"><textarea class="kindtext" rows="2" bind:value={r.text} maxlength="300" aria-label="Dienstleistung auf Rechnung"></textarea></td>
              <td class="textcol"><textarea class="kindtext" rows="2" bind:value={r.invoice_text} maxlength="600" aria-label="Zusatztext auf Rechnung für {r.text}"></textarea></td>
            {:else}
              <td><input type="text" bind:value={r.text} maxlength="100" autocomplete="off" aria-label="Überschrift"></td>
              <td class="typecell">
                <select bind:value={r.fieldType} aria-label="{r.text}: Typ">
                  <option value="text">Text</option>
                  <option value="select">Auswahl</option>
                </select>
              </td>
              <td class="optcol">
                {#if r.fieldType === "select"}
                  <textarea class="opttext" rows="3" bind:value={r.optionsText} placeholder="Ein Eintrag pro Zeile …" aria-label="{r.text}: Auswahloptionen"></textarea>
                {:else}
                  <span class="muted">–</span>
                {/if}
              </td>
              <td class="center"><input type="checkbox" bind:checked={r.pub} aria-label="{r.text}: öffentlich"></td>
              <td class="center"><input type="checkbox" bind:checked={r.req} aria-label="{r.text}: Pflichtfeld"></td>
              <td class="center">
                {#if r.fieldType === "select"}<span class="muted">–</span>
                {:else}<input type="number" class="num rowsin" min="3" max="60" step="1" inputmode="numeric" bind:value={r.nrows} aria-label="{r.text}: Zeilen">{/if}
              </td>
            {/if}
            <td><span class="acts"><button type="button" class="btn small secondary" disabled={i === 0 || busy} aria-label="nach oben" title="Nach oben" onclick={() => move(i, -1)}>↑</button>
              <button type="button" class="btn small secondary" disabled={i === rows.length - 1 || busy} aria-label="nach unten" title="Nach unten" onclick={() => move(i, 1)}>↓</button></span></td>
            <td class="rowacts"><button type="button" class="act" disabled={busy} title="löschen" aria-label="{isKind ? r.title || r.text : r.text} löschen" onclick={() => del(r)}><Icon name="trash" /></button></td>
          </tr>
        {/each}
      </tbody>
    </table>
    </fieldset>
    <div class="actions gap"><button type="button" class="btn" class:busy disabled={busy} onclick={saveAll}>Speichern</button></div>
  </div>
  <form class="card form" onsubmit={(e) => { e.preventDefault(); void add(); }}>
    <fieldset><legend>{isKind ? "Neue Dienstleistung" : "Neues Sitzungsfeld"}</legend>
    {#if isKind}
      <div class="field"><label for="o-key">Kürzel (ein Buchstabe)</label><input id="o-key" type="text" class="key" bind:value={freshKey} maxlength="1" autocomplete="off" autocapitalize="characters"></div>
      <div class="field"><label for="o-title">Bezeichnung</label><input id="o-title" type="text" bind:value={freshTitle} maxlength="60" autocomplete="off"></div>
      <div class="field check"><label data-tip={TIP_SIT}><input type="checkbox" bind:checked={freshSit}> zählt als Sitzung</label></div>
      <div class="field check"><label data-tip={TIP_TREAT}><input type="checkbox" bind:checked={freshCounts}> zählt als Behandlung für die Krankenkassa</label></div>
      <div class="field check"><label><input type="checkbox" bind:checked={freshDiag}> Diagnose auf Rechnung</label></div>
      <div class="field"><label for="o-fee">Rechnungsbetrag (€, optional)</label><input id="o-fee" type="text" class="num feein" inputmode="decimal" bind:value={freshFee} maxlength="10" autocomplete="off"
        onblur={() => { const m = freshFee.trim() ? parseMoney(freshFee) : null; if (m && !m.startsWith("-")) freshFee = formatMoney(m); }}><small class="fhelp">Leer = Standardhonorar ({term("Klient:in")} / Dauer / Praxis); sonst wird dieser Betrag auf der Rechnung verwendet.</small></div>
      <div class="field"><label for="o-vat">USt-Satz (%)</label><input id="o-vat" type="text" class="num vatin" inputmode="decimal" bind:value={freshVat} maxlength="5" autocomplete="off"
        onblur={() => { const v = parseVat(freshVat); if (v !== null) freshVat = formatVat(v); }}><small class="fhelp">0 = steuerbefreit (z. B. 0, 10 oder 20).</small></div>
      <div class="field"><label for="o-new">Dienstleistung auf Rechnung</label><textarea id="o-new" rows="2" bind:value={fresh} maxlength="300" required></textarea></div>
      <div class="field"><label for="o-text">Zusatztext auf Rechnung</label><textarea id="o-text" rows="2" bind:value={freshText} maxlength="600"></textarea></div>
    {:else}
      <div class="field"><label for="o-new">Überschrift</label><input id="o-new" type="text" bind:value={fresh} maxlength="100" autocomplete="off" required></div>
      <div class="field"><label for="o-type">Typ</label>
        <select id="o-type" bind:value={freshFieldType}>
          <option value="text">Textfeld</option>
          <option value="select">Auswahl (Mehrfachauswahl)</option>
        </select>
      </div>
      {#if freshFieldType === "select"}
        <div class="field"><label for="o-options">Auswahloptionen</label>
          <textarea id="o-options" rows="4" bind:value={freshOptions} placeholder="Ein Eintrag pro Zeile …"></textarea>
          <small class="fhelp">Ein Eintrag pro Zeile (höchstens 200 Einträge à 100 Zeichen); in der Sitzung als durchsuchbare Mehrfachauswahl.</small>
        </div>
      {/if}
      <div class="field check"><label><input type="checkbox" bind:checked={freshPub}> öffentlich</label></div>
      <div class="field check"><label><input type="checkbox" bind:checked={freshReq}> Pflichtfeld</label></div>
    {/if}
    </fieldset>
    <div class="actions"><button class="btn secondary" disabled={busy || !fresh.trim() || (isKind && freshKey.trim().length !== 1)}>Hinzufügen</button></div>
  </form>
{/if}

<style>
  input.rowsin, input.vatin { width: 4.8em; min-width: 0; }
  input.feein { width: 6.2em; min-width: 0; }
  td.vatcell, td.feecell, td.typecell { width: 1%; }
  /* Dienstleistungen (session kinds) and Sitzungsfelder use the whole width so textareas have room. */
  .form.full { max-width: none; }
  .form.full th.narrow { width: 1%; white-space: normal; min-width: 6.5em; }
  .form.full td.center, td.center { text-align: center; }
  .form.full .textcol { width: 34%; }
  .form.full .optcol { width: 34%; }
  .form.full textarea.kindtext, .form.full textarea.opttext { min-width: 220px; }
  .form.full td.titlecell input { min-width: 140px; }
  /* "?" with a hover text in a column header */
  .qmark { display: inline-flex; align-items: center; justify-content: center; width: 1.2em; height: 1.2em; border-radius: 50%;
    border: 1px solid currentColor; font-size: .8em; font-weight: 700; cursor: help; vertical-align: middle; color: var(--accent); }
</style>
