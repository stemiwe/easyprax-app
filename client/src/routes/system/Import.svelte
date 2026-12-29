<script lang="ts">
  // Data import: clients, sessions (notes into the session fields) or old invoices, from a CSV file or rows pasted
  // from Excel; or session notes from a folder of Word files. The core checks every row by the rules of the forms
  // (preview writes nothing); every row that can become a record comes in, values that don't fit are left out.
  import { onMount } from "svelte";
  import type { ImportField, ImportKind, ImportMatchBy, ImportPreview, SessionField, WordFolder, WordPreview } from "../../lib/api";
  import { ask } from "../../lib/confirm.svelte";
  import { formatDate, formatMoney } from "../../lib/format";
  import { href } from "../../lib/router.svelte";
  import { core, errorText, list, term, toast } from "../../lib/state.svelte";
  import { formatUnits } from "../../lib/units";

  type Kind = ImportKind | "word";
  const SHOW = 100;
  const WORD_PATTERN = "X_$kürzel_$datum[dd.mm.yyyy]";
  let kind = $state<Kind>("clients");
  let matchBy = $state<ImportMatchBy>("kuerzel");
  let text = $state("");
  let fileName = $state("");
  let preview = $state<ImportPreview | null>(null);
  // The header line the current preview (and its column mapping) was made for.
  let checkedHeader = "";
  let busy = $state(false);
  let error = $state("");
  // One switch for the preview: everything, only the rows and columns with a problem, or only the rows that
  // overwrite an existing record.
  let view = $state<"all" | "problems" | "updates">("all");
  const onlyProblems = $derived(view === "problems");
  // Only the first SHOW rows until "alle anzeigen".
  let showAll = $state(false);
  // Existing records (clients by Kürzel or name, sessions by Nr. or day, imported invoices by number) are
  // overwritten instead of skipped; only the identifying column is required then.
  let overwrite = $state(false);
  let columns = $state<ImportField[]>([]);
  // Word import
  let folder = $state<WordFolder | null>(null);
  let pattern = $state(WORD_PATTERN);
  let fieldId = $state("");
  let sessionFields = $state<SessionField[]>([]);
  let word = $state<WordPreview | null>(null);

  const NAMES: Record<ImportKind, string> = { clients: "Klient:innen", sessions: "Sitzungen", invoices: "Rechnungen" };
  const MATCH: Record<ImportMatchBy, string> = { kuerzel: "Kürzel", name: "Name", email: "E-Mail-Adresse" };
  const tabular = $derived(kind !== "word");
  const canOverwrite = $derived(kind === "clients" || kind === "sessions" || kind === "invoices");
  const ready = $derived(!!preview && !preview.problems.length && preview.ok > 0);
  const hasProblem = (r: { errors: string[]; warnings: string[] }) => r.errors.length > 0 || r.warnings.length > 0;
  const allMapped = $derived(preview ? preview.mapping.map((m, i) => ({ i, m })).filter((x) => x.m) : []);
  const problemColumns = $derived(new Set(preview ? preview.rows.flatMap((r) => r.fields) : []));
  const mapped = $derived(onlyProblems ? allMapped.filter((x) => problemColumns.has(x.m!)) : allMapped);
  const label = (name: string) => term(preview?.fields.find((f) => f.name === name)?.label ?? name);
  const shownRows = $derived(preview ? (view === "problems" ? preview.rows.filter(hasProblem) : view === "updates" ? preview.rows.filter((r) => r.update) : preview.rows) : []);
  const rows = $derived(showAll ? shownRows : shownRows.slice(0, SHOW));
  const wordShown = $derived(word ? (onlyProblems ? word.rows.filter(hasProblem) : word.rows) : []);

  const NUMERIC = new Set(["fee", "minutes", "amount", "units", "number", "nr"]);

  /** The columns the chosen kind can take, shown before anything is pasted (header row to copy into Excel). */
  async function loadColumns(): Promise<void> {
    if (kind === "word") { columns = []; return; }
    try { columns = (await core("import_preview", { kind, text: "x", match_by: matchBy, overwrite: canOverwrite && overwrite })).fields; } catch { columns = []; }
  }
  onMount(() => { void loadColumns(); });

  async function copyHeader(): Promise<void> {
    try {
      await navigator.clipboard.writeText(columns.map((f) => term(f.label)).join("\t"));
      toast("Kopfzeile kopiert: in die erste Zeile der Excel-Tabelle einfügen.");
    } catch {
      error = "Kopieren hat nicht geklappt.";
    }
  }

  function shown(name: string, value: string | undefined): string {
    if (!value) return "";
    if (/^\d{4}-\d{2}-\d{2}$/.test(value)) return formatDate(value);
    if (name === "fee" || name === "amount") return formatMoney(value);
    if (name === "units" && /^\d+(\.\d+)?$/.test(value)) return formatUnits(Number(value));
    return value;
  }

  /** CSV files from Excel are often Windows-1252; UTF-8 is tried first. */
  async function readFile(input: HTMLInputElement): Promise<void> {
    const file = input.files?.[0];
    if (!file) return;
    if (file.size > 10 * 1024 * 1024) { error = "Die Datei ist größer als 10 MB."; return; }
    const bytes = await file.arrayBuffer();
    try {
      text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    } catch {
      text = new TextDecoder("windows-1252").decode(bytes);
    }
    fileName = file.name;
    input.value = "";
    await check();
  }

  const headerOf = (t: string) => t.replace(/^\uFEFF/, "").split(/\r?\n/, 1)[0].trim();

  async function check(mapping?: (string | null)[]): Promise<void> {
    if (kind === "word") return;
    if (!text.trim()) { error = "Bitte eine Datei wählen oder Zeilen einfügen."; preview = null; return; }
    // A column mapping belongs to the header it was made for: new data (another header) is mapped afresh, so a
    // wrong paste before does not leave "Pflichtspalte fehlt" behind (Stefan 2026-12-07).
    if (mapping && (!preview || headerOf(text) !== checkedHeader)) mapping = undefined;
    busy = true; error = ""; showAll = false;
    try {
      const header = headerOf(text);
      preview = await core("import_preview", { kind, text, mapping, match_by: matchBy, overwrite: canOverwrite && overwrite });
      checkedHeader = header;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  function remap(column: number, value: string): void {
    if (!preview) return;
    const next = preview.mapping.map((m, i) => (i === column ? value || null : m === value && value ? null : m));
    void check(next);
  }

  async function run(): Promise<void> {
    if (kind === "word" || !preview || !ready || busy) return;
    const what = term(`${preview.ok} ${NAMES[kind]}`);
    const skip = preview.failed ? ` ${preview.failed} Zeile(n) lassen sich nicht übernehmen und werden übersprungen.` : "";
    const updating = canOverwrite && overwrite && preview.updated > 0;
    if (updating) {
      // One bullet per fact (Stefan 2026-12-08).
      const created = preview.ok - preview.updated;
      const points = [
        `${preview.updated} bestehende ${term(kind === "clients" ? "Klient:in(nen)" : kind === "invoices" ? "Rechnung(en)" : "Sitzung(en)")} werden überschrieben.`,
        created ? `${created} werden neu angelegt.` : "",
        "Gefüllte Zellen ersetzen, was jetzt gespeichert ist; das lässt sich nicht rückgängig machen.",
        "Leere Zellen ändern nichts.",
        preview.failed ? `${preview.failed} Zeile(n) lassen sich nicht übernehmen und werden übersprungen.` : "",
      ].filter(Boolean);
      if (!(await ask("Achtung, möglicher Datenverlust:", "Überschreiben und importieren", true, [...points, "Trotzdem importieren?"]))) return;
    } else if (!(await ask(`${what} jetzt importieren?${skip}`, "Importieren"))) return;
    busy = true; error = "";
    try {
      const r = await core("import_run", { kind, text, mapping: preview.mapping, match_by: matchBy, overwrite: canOverwrite && overwrite });
      const parts = [r.created ? `${r.created} neu importiert` : "", r.updated ? `${r.updated} überschrieben` : "", r.skipped ? `${r.skipped} übersprungen` : ""].filter(Boolean);
      toast(`${term(NAMES[kind])}: ${parts.join(", ")}.`);
      preview = null; text = ""; fileName = ""; view = "all"; overwrite = false;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function switchKind(next: Kind): Promise<void> {
    kind = next; preview = null; word = null; view = "all"; overwrite = false; error = "";
    if (next === "word" && !sessionFields.length) {
      try {
        sessionFields = await list("session_field");
        fieldId = sessionFields[0]?.id ?? "";
      } catch (e) { error = errorText(e); }
    }
    void loadColumns();
    if (next !== "word" && text.trim()) void check();
  }

  function switchMatch(next: ImportMatchBy): void {
    matchBy = next;
    void loadColumns();
    if (text.trim()) void check();
  }

  // ---- Word files ----
  async function pickFolder(): Promise<void> {
    busy = true; error = "";
    try {
      folder = await core("import_word_folder", {});
      await checkWord();
    } catch (e) {
      if ((e as { code?: string }).code !== "cancelled") error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function checkWord(): Promise<void> {
    if (!folder) { error = "Bitte zuerst einen Ordner wählen."; return; }
    busy = true; error = ""; showAll = false;
    try {
      word = await core("import_word_preview", { pattern, field_id: fieldId });
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function runWord(): Promise<void> {
    if (!word || !word.ok || word.problems.length || busy) return;
    const skip = word.failed ? ` ${word.failed} Datei(en) werden übersprungen.` : "";
    if (!(await ask(`${word.ok} Word-Datei(en) als Sitzungsnotizen übernehmen?${skip}`, "Importieren"))) return;
    busy = true; error = "";
    try {
      const r = await core("import_word_run", { pattern, field_id: fieldId });
      const parts = [r.created ? `${r.created} neue Sitzung(en)` : "", r.filled ? `${r.filled} Sitzung(en) ergänzt` : "", r.skipped ? `${r.skipped} übersprungen` : ""].filter(Boolean);
      toast(`Word-Import: ${parts.join(", ")}.`);
      word = null; view = "all";
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#snippet viewSwitch()}
  <div class="segmented" role="group" aria-label="Was wird gezeigt?">
    <button type="button" class:on={view === "all"} aria-pressed={view === "all"} onclick={() => (view = "all")}>Alle Daten zeigen</button>
    <button type="button" class:on={onlyProblems} aria-pressed={onlyProblems} onclick={() => (view = "problems")}>Nur {tabular ? "Zeilen und Spalten" : "Dateien"} mit Problemen</button>
    {#if tabular && overwrite && preview?.updated}
      <button type="button" class:on={view === "updates"} aria-pressed={view === "updates"} onclick={() => (view = "updates")}>Nur überschriebene</button>
    {/if}
  </div>
{/snippet}

<ul class="explain muted">
  <li>{term("Klient:innen")}, Sitzungen oder alte Rechnungen aus einer CSV-Datei übernehmen oder Zeilen direkt aus Excel einfügen.</li>
  <li>Sitzungsnotizen aus einem Ordner mit Word-Dateien übernehmen (Punkt „Sitzungen aus Word-Dateien“).</li>
  <li>Die erste Zeile enthält die Spaltenüberschriften; sie werden automatisch zugeordnet und lassen sich unten ändern.</li>
  <li>Jede Zeile wird übernommen: Werte, die nicht passen, werden weggelassen und in der Vorschau gezeigt.</li>
  <li>Übersprungen werden nur Zeilen ohne Pflichtwert und solche, die es schon gibt (außer mit „Bestehende Daten überschreiben“).</li>
  <li>Die Vorschau speichert noch nichts; erst „importieren“ übernimmt die Daten.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="card form wide">
  <fieldset>
    <legend>Was wird importiert?</legend>
    <div class="choices-inline">
      <label><input type="radio" name="imp-kind" checked={kind === "clients"} onchange={() => switchKind("clients")}> {term("Klient:innen")}</label>
      <label><input type="radio" name="imp-kind" checked={kind === "sessions"} onchange={() => switchKind("sessions")}> Sitzungen</label>
      <label><input type="radio" name="imp-kind" checked={kind === "invoices"} onchange={() => switchKind("invoices")}> Rechnungen</label>
      <label><input type="radio" name="imp-kind" checked={kind === "word"} onchange={() => switchKind("word")}> Sitzungen aus Word-Dateien</label>
    </div>
  </fieldset>

  {#if kind === "sessions" || kind === "invoices"}
    <fieldset>
      <legend>{term("Klient:in")} erkennen über</legend>
      <div class="choices-inline">
        {#each ["kuerzel", "name", "email"] as const as m (m)}
          <label><input type="radio" name="imp-match" checked={matchBy === m} onchange={() => switchMatch(m)}> {MATCH[m]}</label>
        {/each}
      </div>
    </fieldset>
  {/if}

  <fieldset><legend>{kind === "word" ? "Word-Dateien" : "Daten"}</legend>
  {#if kind === "word"}
    <ul class="explain muted">
      <li>Jede Word-Datei (.docx) im gewählten Ordner wird zum Text einer Sitzung.</li>
      <li>Der Dateiname sagt, zu wem und wann: Er folgt dem Muster unten.</li>
      <li><code>$kürzel</code> = Kürzel der/des {term("Klient:in")}.</li>
      <li><code>$datum[dd.mm.yyyy]</code> = Datum der Sitzung; in der Klammer das Format: <code>dd</code> Tag, <code>mm</code> Monat, <code>yyyy</code> Jahr (auch <code>tt</code>, <code>jjjj</code>, <code>yy</code>, <code>d</code>, <code>m</code>).</li>
      <li><code>*</code> = beliebiger Text; alles andere muss genau so im Dateinamen stehen.</li>
      <li>Gibt es an dem Tag schon eine Sitzung mit leerem Feld, kommt der Text dort hinein; sonst entsteht eine neue Sitzung.</li>
      <li>Ältere .doc-Dateien zuerst in Word als .docx speichern. Die Dateien selbst bleiben unverändert.</li>
    </ul>
    <div class="field">
      <span class="label">Ordner</span>
      <div class="row-inline">
        <button type="button" class="btn secondary" class:busy disabled={busy} onclick={pickFolder}>{folder ? "Anderen Ordner wählen …" : "Ordner wählen …"}</button>
        {#if folder}<span>{folder.folder}: {folder.files} Word-Datei(en){folder.old_format ? `, ${folder.old_format} im alten .doc-Format` : ""}</span>{/if}
      </div>
    </div>
    <div class="field">
      <label for="w-pattern">Muster für den Dateinamen (ohne .docx)</label>
      <input id="w-pattern" type="text" bind:value={pattern} spellcheck="false" autocomplete="off">
      <small class="muted">Beispiel: <code>X_NiMu_05.03.2026.docx</code> passt zu <code>{WORD_PATTERN}</code>.</small>
    </div>
    <div class="field">
      <label for="w-field">Text kommt in das Sitzungsfeld</label>
      <select id="w-field" bind:value={fieldId}>
        {#each sessionFields as f (f.id)}<option value={f.id}>{f.label}</option>{/each}
      </select>
      <small class="muted"><a href={href("/einstellungen/sitzungen")}>Sitzungsfelder bearbeiten</a></small>
    </div>
    <div class="actions"><button type="button" class="btn secondary" class:busy disabled={busy || !folder} onclick={checkWord}>Vorschau</button></div>
  {:else}
    {#if columns.length}
      <div class="field">
        <span class="label">Mögliche Spalten (* = Pflicht)</span>
        <p class="import-columns">{#each columns as f, i (f.name)}{i ? " · " : ""}<span class:required={f.required}>{term(f.label)}{f.required ? " *" : ""}</span>{/each}</p>
        <div><button type="button" class="btn secondary small" onclick={copyHeader}>Kopfzeile kopieren</button></div>
      </div>
    {/if}
    {#if kind === "sessions"}
      <ul class="explain muted">
        <li>Jede Sitzung wird der/dem {term("Klient:in")} über die gewählte Spalte zugeordnet ({MATCH[matchBy]}).</li>
        <li>Zuerst die {term("Klient:innen")} importieren.</li>
        <li>Notizen kommen in die <a href={href("/einstellungen/sitzungen")}>Sitzungsfelder</a>, je Feld eine Spalte.</li>
      </ul>
    {:else if kind === "invoices"}
      <ul class="explain muted">
        <li>Für Rechnungen aus der Zeit vor easyPrax.</li>
        <li>Sie werden mit ihrer alten Nummer als abgeschlossen und versendet übernommen.</li>
        <li>{term("Klient:in")} über die gewählte Spalte ({MATCH[matchBy]}); zuerst die {term("Klient:innen")} importieren.</li>
        <li>Ohne „Bezahlt am“ gelten Überweisungen als offen.</li>
        <li>Es wird kein PDF gespeichert: Bei Bedarf wird es mit den heutigen Einstellungen neu erstellt.</li>
      </ul>
    {:else}
      <ul class="explain muted">
        <li>Das Kürzel kommt aus der Spalte „Kürzel“; fehlt sie, wird es aus dem Namen gebildet (z. B. NiMu).</li>
        <li>Der Beginn ergibt sich aus der ersten Behandlungssitzung; eine Spalte „Beginn“ zählt nur, wenn sie früher liegt.</li>
      </ul>
    {/if}
    <div class="field">
      <label for="imp-file">CSV-Datei</label>
      <input id="imp-file" type="file" accept=".csv,.txt,.tsv,text/csv,text/plain" onchange={(e) => readFile(e.currentTarget)}>
      {#if fileName}<small>Gelesen: {fileName}</small>{/if}
    </div>
    <div class="field">
      <label for="imp-text">oder Zeilen aus Excel einfügen</label>
      <textarea id="imp-text" rows="6" bind:value={text} placeholder={kind === "clients" ? "Nachname	Vorname	Kürzel	E-Mail	Geburtsdatum	…" : kind === "invoices" ? "Kürzel	Rechnungsnummer	Rechnungsdatum	Betrag	Bezahlt am	…" : "Kürzel	Datum	Dauer	Notiz	…"} spellcheck="false"></textarea>
    </div>
    {#if canOverwrite}
      <div class="field check">
        <label><input type="checkbox" bind:checked={overwrite} onchange={() => { if (view === "updates") view = "all"; void loadColumns(); if (text.trim()) void check(preview?.mapping); }}> Bestehende Daten überschreiben</label>
        <ul class="explain muted">
          <li>Zum Ergänzen von Spalten nach einem früheren Import: Pflicht ist dann nur die Spalte, die den Eintrag erkennt.</li>
          <li>{kind === "clients" ? "Gleiches Kürzel = dieselbe Person (ohne Spalte „Kürzel“: gleicher Vor- und Nachname)." : kind === "invoices" ? "Gleiche Rechnungsnummer = dieselbe Rechnung; nur früher importierte Rechnungen werden überschrieben, in easyPrax abgeschlossene nie." : `Gleiche:r ${term("Klient:in")} und gleiche „Nr.“ (laufende Nummer der Sitzung, 1 = erste) = dieselbe Sitzung; ohne Nr.: gleicher Tag.`}</li>
          <li>Gefüllte Zellen ersetzen, was gespeichert ist; leere Zellen ändern nichts.</li>
          <li>Findet eine Zeile nichts, wird sie neu angelegt, wenn die üblichen Pflichtspalten gefüllt sind; sonst wird sie übersprungen.</li>
          <li>Ohne Häkchen werden Zeilen, die es schon gibt, übersprungen.</li>
        </ul>
      </div>
    {/if}
    <div class="actions"><button type="button" class="btn secondary" class:busy disabled={busy} onclick={() => check(preview?.mapping)}>Vorschau</button></div>
  {/if}
  </fieldset>
</div>

{#if tabular && preview}
  {#each preview.problems as p (p)}<p class="msg error" role="alert">{p}</p>{/each}
  {#if preview.header.length}
    <details class="card" open>
      <summary>Spalten zuordnen ({allMapped.length} von {preview.header.length} übernommen)</summary>
      <table class="fieldset">
        <thead><tr><th>Spalte in der Datei</th><th>wird zu</th></tr></thead>
        <tbody>
          {#each preview.header as h, i (i)}
            <tr><td>{h || `(Spalte ${i + 1})`}</td>
              <td><select aria-label="Spalte {h || i + 1} wird zu" value={preview.mapping[i] ?? ""} disabled={busy} onchange={(e) => remap(i, e.currentTarget.value)}>
                <option value="">– nicht übernehmen –</option>
                {#each preview.fields as f (f.name)}<option value={f.name}>{term(f.label)}{f.required ? " *" : ""}</option>{/each}
              </select></td></tr>
          {/each}
        </tbody>
      </table>
      <small class="muted">* Pflichtspalte</small>
    </details>
  {/if}
  {#if preview.rows.length}
    <div class="card scroll">
    <fieldset><legend>Vorschau</legend>
    <p class="muted">{preview.ok - preview.updated} werden neu übernommen{#if preview.updated}{" · "}<strong class="warn">{preview.updated} werden überschrieben</strong>{/if} · {#if preview.failed}<strong class="err">{preview.failed} übersprungen</strong>{:else}keine übersprungen{/if}{preview.truncated ? " · mehr als 5000 Zeilen: der Rest fehlt" : ""}</p>
    {@render viewSwitch()}
      <table class="reflow import-preview">
        <thead><tr><th class="num">Zeile</th>{#each mapped as x (x.i)}<th class:num={NUMERIC.has(x.m!)}>{label(x.m!)}</th>{/each}<th>Prüfung</th></tr></thead>
        <tbody>
          {#each rows as r (r.line)}
            <tr class:bad={r.errors.length > 0}>
              <td class="num">{r.line}</td>
              {#each mapped as x (x.i)}<td class="wrap" class:num={NUMERIC.has(x.m!)} data-label={label(x.m!)}>{shown(x.m!, r.values[x.m!])}</td>{/each}
              <td class="wrap" data-label="Prüfung">
                {#each r.errors as e (e)}<span class="err">Übersprungen: {e}</span><br>{/each}
                {#each r.warnings as w (w)}<span class="warn">{w}</span><br>{/each}
                {#if !hasProblem(r)}<span class="ok">in Ordnung</span>{/if}
              </td>
            </tr>
          {:else}<tr><td colspan={mapped.length + 2} class="muted">{view === "updates" ? "Keine Zeile überschreibt etwas." : "Keine Probleme."}</td></tr>{/each}
        </tbody>
      </table>
      {#if shownRows.length > SHOW && !showAll}
        <p class="muted">Die ersten {SHOW} von {shownRows.length} Zeilen werden gezeigt. <button type="button" class="btn secondary small" onclick={() => (showAll = true)}>Alle anzeigen</button></p>
      {/if}
    </fieldset>
    </div>
  {/if}
  {#if !preview.problems.length && preview.rows.length}
    <div class="actions gap">
      <button type="button" class="btn" class:busy disabled={!ready || busy} onclick={run}>{preview.ok} {term(NAMES[kind as ImportKind])} importieren{preview.updated ? ` (${preview.updated} überschreiben)` : ""}</button>
      {#if !ready}<span class="muted">Keine Zeile lässt sich übernehmen: Spalten anders zuordnen oder die Datei prüfen.</span>{:else if preview.failed}<span class="muted">{preview.failed} Zeile(n) werden übersprungen.</span>{/if}
    </div>
  {/if}
{/if}

{#if kind === "word" && word}
  {#each word.problems as p (p)}<p class="msg error" role="alert">{p}</p>{/each}
  {#if word.rows.length}
    <div class="card scroll">
    <fieldset><legend>Vorschau</legend>
    <p class="muted">{word.ok} werden übernommen · {#if word.failed}<strong class="err">{word.failed} übersprungen</strong>{:else}keine übersprungen{/if}{word.truncated ? " · mehr als 5000 Dateien: der Rest fehlt" : ""}</p>
    {@render viewSwitch()}
      <table class="reflow import-preview">
        <thead><tr><th>Datei</th><th>Kürzel</th><th>{term("Klient:in")}</th><th class="num">Datum</th><th class="num">Zeichen</th><th>Anfang des Textes</th><th>Prüfung</th></tr></thead>
        <tbody>
          {#each showAll ? wordShown : wordShown.slice(0, SHOW) as r (r.file)}
            <tr class:bad={r.errors.length > 0}>
              <td class="wrap">{r.file}</td>
              <td data-label="Kürzel">{r.kuerzel}</td>
              <td data-label={term("Klient:in")}>{r.client}</td>
              <td class="num" data-label="Datum">{r.date ? formatDate(r.date) : ""}</td>
              <td class="num" data-label="Zeichen">{r.chars || ""}</td>
              <td class="wrap clip" data-label="Anfang">{r.snippet}</td>
              <td class="wrap" data-label="Prüfung">
                {#each r.errors as e (e)}<span class="err">Übersprungen: {e}</span><br>{/each}
                {#each r.warnings as w (w)}<span class="warn">{w}</span><br>{/each}
                {#if !r.errors.length}<span class="ok">{r.action === "fill" ? "ergänzt die Sitzung dieses Tages" : "neue Sitzung"}</span>{/if}
              </td>
            </tr>
          {:else}<tr><td colspan="7" class="muted">Keine Probleme.</td></tr>{/each}
        </tbody>
      </table>
      {#if wordShown.length > SHOW && !showAll}
        <p class="muted">Die ersten {SHOW} von {wordShown.length} Dateien werden gezeigt. <button type="button" class="btn secondary small" onclick={() => (showAll = true)}>Alle anzeigen</button></p>
      {/if}
    </fieldset>
    </div>
    {#if !word.problems.length}
      <div class="actions gap">
        <button type="button" class="btn" class:busy disabled={!word.ok || busy} onclick={runWord}>{word.ok} Datei(en) übernehmen</button>
        {#if !word.ok}<span class="muted">Keine Datei lässt sich übernehmen: Muster oder Dateinamen prüfen.</span>{/if}
      </div>
    {/if}
  {/if}
{/if}

<style>
  .warn { color: #7a4a00; }
  .label { display: block; font-weight: 600; margin-bottom: 4px; }
  .import-columns { margin: 0 0 8px; line-height: 1.6; }
  .import-columns .required { font-weight: 600; }
  .row-inline { display: flex; flex-wrap: wrap; gap: 8px 12px; align-items: center; }
  details.card > summary { cursor: pointer; font-weight: 600; }
  details.card[open] > summary { margin-bottom: 8px; }
</style>
