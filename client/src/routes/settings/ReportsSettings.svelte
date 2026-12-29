<script lang="ts">
  // Settings for Reports, Insurer blank PDF forms, and Insurer application reminders.
  import type { InsurerForm, ReportKind, ReportTemplate } from "../../lib/api";
  import { ask } from "../../lib/confirm.svelte";
  import { demo } from "../../lib/env";
  import { bytesToBase64, fileSize, formatDate } from "../../lib/format";
  import { downloadPdf } from "../../lib/pdf";
  import { app, core, errorCode, errorText, list, loadPractice, remove, save, term, toast } from "../../lib/state.svelte";
  import Dialog from "../../lib/components/Dialog.svelte";
  import Field from "../../lib/components/Field.svelte";
  import Hint from "../../lib/components/Hint.svelte";
  import Icon from "../../lib/components/Icon.svelte";

  type SubTab = "templates" | "forms" | "reminders";

  const KINDS: { value: ReportKind; label: string }[] = [
    { value: "ZB", label: "Zeitbestätigung (Arbeitgeber:in / Schule)" },
    { value: "BB", label: "Behandlungsbestätigung" },
    { value: "BF", label: "Befund / Bericht" },
    { value: "BR", label: "Freier Brief" },
  ];

  let sub = $state<SubTab>("templates");
  let loading = $state(true);
  let busy = $state("");
  let error = $state("");

  let templates = $state<ReportTemplate[]>([]);
  let forms = $state<InsurerForm[]>([]);

  // Template dialog
  let tplOpen = $state(false);
  let tplId = $state("");
  let tplKind = $state<ReportKind>("BF");
  let tplName = $state("");
  let tplTitle = $state("");
  let tplBody = $state("");
  let tplError = $state("");

  // Insurer form upload
  let formTitle = $state("");
  let formFile = $state<File | null>(null);
  let formInput = $state<HTMLInputElement | undefined>();

  // Application reminder thresholds (Practice)
  let freeSessions = $state(app.practice?.free_sessions ?? 10);
  let firstAppSessions = $state(app.practice?.application_first_sessions ?? 7);
  let warnSessions = $state(app.practice?.approval_warn_sessions ?? 2);
  let warnDays = $state(app.practice?.approval_warn_days ?? 30);
  let openDays = $state(app.practice?.application_open_days ?? 28);

  async function loadAll(): Promise<void> {
    loading = true;
    error = "";
    try {
      [templates, forms] = await Promise.all([
        list("report_template"),
        list("insurer_form"),
      ]);
      const p = app.practice;
      if (p) {
        freeSessions = p.free_sessions;
        firstAppSessions = p.application_first_sessions;
        warnSessions = p.approval_warn_sessions;
        warnDays = p.approval_warn_days;
        openDays = p.application_open_days;
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  // ---- Report templates ----

  function openNewTemplate(): void {
    tplId = "";
    tplKind = "BF";
    tplName = "";
    tplTitle = "";
    tplBody = "";
    tplError = "";
    tplOpen = true;
  }

  function openEditTemplate(t: ReportTemplate): void {
    tplId = t.id;
    tplKind = t.kind;
    tplName = t.name;
    tplTitle = t.title;
    tplBody = t.body;
    tplError = "";
    tplOpen = true;
  }

  async function saveTemplate(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    if (!tplName.trim()) { tplError = "Bitte einen Namen für die Vorlage angeben."; return; }
    if (!tplBody.trim()) { tplError = "Bitte einen Vorlagentext eingeben."; return; }
    busy = "tpl-save";
    tplError = "";
    try {
      await save(
        "report_template",
        { kind: tplKind, name: tplName.trim(), title: tplTitle.trim(), body: tplBody },
        tplId || undefined,
      );
      tplOpen = false;
      toast("Berichtsvorlage gespeichert.");
      await loadAll();
    } catch (e) {
      tplError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function moveTemplate(i: number, step: number): Promise<void> {
    const j = i + step;
    if (busy || j < 0 || j >= templates.length) return;
    busy = "tpl-move";
    error = "";
    try {
      const a = templates[i], b = templates[j];
      await save("report_template", { position: j + 1 }, a.id);
      await save("report_template", { position: i + 1 }, b.id);
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteTemplate(t: ReportTemplate): Promise<void> {
    if (busy) return;
    if (!(await ask(`Berichtsvorlage „${t.name}“ wirklich löschen?`, "Löschen", true))) return;
    busy = t.id;
    error = "";
    try {
      await remove("report_template", t.id);
      toast("Berichtsvorlage gelöscht.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  // ---- Insurer blank forms ----

  async function uploadForm(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    if (!formTitle.trim()) { error = "Bitte eine Bezeichnung für das Blankoformular eingeben."; return; }
    if (!formFile) { error = "Bitte eine PDF-Datei auswählen."; return; }
    if (formFile.type && formFile.type !== "application/pdf" && !formFile.name.toLowerCase().endsWith(".pdf")) {
      error = "Nur PDF-Dateien sind als Blankoformular erlaubt.";
      return;
    }
    busy = "form-up";
    error = "";
    try {
      const bytes = new Uint8Array(await formFile.arrayBuffer());
      const ref = await core("blob_put", {
        name: formFile.name,
        mime: "application/pdf",
        data: bytesToBase64(bytes),
        purpose: "file",
      });
      await save("insurer_form", { title: formTitle.trim(), file: ref });
      formTitle = "";
      formFile = null;
      if (formInput) formInput.value = "";
      toast("Blankoformular gespeichert.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function downloadForm(f: InsurerForm): Promise<void> {
    if (busy) return;
    busy = `dl-${f.id}`;
    error = "";
    try {
      const filename = f.file.name || `${f.title}.pdf`;
      if (demo) {
        const res = await core("blob_get", { id: f.file.id });
        downloadPdf(res.data, filename);
        toast("Blankoformular heruntergeladen.");
      } else {
        const args: { id: string; filename: string; path?: string } = { id: f.file.id, filename };
        if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${filename}`;
        await core("file_export", args);
        toast("Blankoformular gespeichert.");
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteForm(f: InsurerForm): Promise<void> {
    if (busy) return;
    if (!(await ask(`Blankoformular „${f.title}“ löschen?`, "Löschen", true))) return;
    busy = f.id;
    error = "";
    try {
      await remove("insurer_form", f.id);
      toast("Blankoformular gelöscht.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  // ---- Application reminder thresholds ----

  async function saveReminders(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    busy = "rem-save";
    error = "";
    try {
      await save("practice", {
        free_sessions: Number(freeSessions),
        application_first_sessions: Number(firstAppSessions),
        approval_warn_sessions: Number(warnSessions),
        approval_warn_days: Number(warnDays),
        application_open_days: Number(openDays),
      });
      await loadPractice();
      toast("Antrags-Erinnerungen gespeichert.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<div class="segmented" role="tablist" aria-label="Berichte und Anträge">
  <button type="button" role="tab" aria-selected={sub === "templates"} class:on={sub === "templates"} onclick={() => (sub = "templates")}>Berichtsvorlagen</button>
  <button type="button" role="tab" aria-selected={sub === "forms"} class:on={sub === "forms"} onclick={() => (sub = "forms")}>Blankoformulare</button>
  <button type="button" role="tab" aria-selected={sub === "reminders"} class:on={sub === "reminders"} onclick={() => (sub = "reminders")}>Antrags-Erinnerungen</button>
</div>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}

{#if loading}
  <p class="muted busy">Wird geladen</p>
{:else if sub === "templates"}
  <Hint>
    <ul>
      <li>Platzhalter in Titel und Text: <code>{"${name}"}</code>, <code>{"${vorname}"}</code>, <code>{"${nachname}"}</code>, <code>{"${anredename}"}</code>, <code>{"${anrede}"}</code>, <code>{"${geburtsdatum}"}</code>, <code>{"${alter}"}</code>, <code>{"${adresse}"}</code>, <code>{"${svnr}"}</code>, <code>{"${versicherung}"}</code>, <code>{"${beruf}"}</code>.</li>
      <li>Behandlung &amp; Termine: <code>{"${beginn}"}</code>, <code>{"${ende}"}</code>, <code>{"${heute}"}</code>, <code>{"${ort_datum}"}</code>, <code>{"${zeitraum}"}</code>, <code>{"${sitzungen}"}</code>, <code>{"${sitzungen_zeitraum}"}</code>, <code>{"${sitzungsliste}"}</code>, <code>{"${sitzungsdaten}"}</code>, <code>{"${erste_sitzung}"}</code>, <code>{"${letzte_sitzung}"}</code>, <code>{"${termin_datum}"}</code>, <code>{"${termin_von}"}</code>, <code>{"${termin_bis}"}</code>.</li>
      <li>Diagnosen &amp; Praxis: <code>{"${diagnosen}"}</code>, <code>{"${diagnosecodes}"}</code>, <code>{"${praxis}"}</code>, <code>{"${therapeut}"}</code>, <code>{"${methode}"}</code>, <code>{"${praxisadresse}"}</code>.</li>
      <li>Geschlechtsformen: <code>{"${g:er|sie}"}</code> oder <code>{"${g:Herr|Frau|}"}</code> (männlich | weiblich | neutral). Formatierung: <code>&lt;b&gt;</code>, <code>&lt;i&gt;</code>, <code>&lt;u&gt;</code>.</li>
      <li>In Zeitbestätigungen (<code>ZB</code>) sind klinische Platzhalter (Diagnosen, SVNR, Methode) aus Datenschutzgründen gesperrt.</li>
    </ul>
  </Hint>

  <div class="card scroll">
    <div class="row">
      <h2>Berichtsvorlagen</h2>
      <button type="button" class="btn small" onclick={openNewTemplate} disabled={!!busy}>+ Neue Vorlage</button>
    </div>
    {#if templates.length}
      <table class="reflow">
        <thead>
          <tr>
            <th>Name</th>
            <th>Art</th>
            <th>Titel</th>
            <th>Reihenfolge</th>
            <th>Aktionen</th>
          </tr>
        </thead>
        <tbody>
          {#each templates as t, i (t.id)}
            <tr>
              <td data-label="Name"><button type="button" class="link" onclick={() => openEditTemplate(t)}>{t.name}</button></td>
              <td data-label="Art"><span class="tag">{t.kind_label ?? t.kind}</span></td>
              <td data-label="Titel" class="wrap">{t.title || "–"}</td>
              <td data-label="Reihenfolge">
                <span class="acts">
                  <button type="button" class="btn small secondary" disabled={i === 0 || !!busy} aria-label="nach oben" onclick={() => moveTemplate(i, -1)}>↑</button>
                  <button type="button" class="btn small secondary" disabled={i === templates.length - 1 || !!busy} aria-label="nach unten" onclick={() => moveTemplate(i, 1)}>↓</button>
                </span>
              </td>
              <td class="rowacts" data-label="Aktionen">
                <button type="button" class="act" disabled={!!busy} title="Bearbeiten" aria-label="{t.name} bearbeiten" onclick={() => openEditTemplate(t)}><Icon name="edit" /></button>
                <button type="button" class="act" disabled={!!busy} title="Löschen" aria-label="{t.name} löschen" onclick={() => deleteTemplate(t)}><Icon name="trash" /></button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <p class="empty">Noch keine Berichtsvorlagen.</p>
    {/if}
  </div>
{:else if sub === "forms"}
  <Hint>
    <ul>
      <li>Leere Antragsformulare der Krankenkassen (PDF, bis 20 MB) zentral ablegen.</li>
      <li>Die Formulare stehen dann direkt bei den Kassenanträgen unter {term("Klient:innen")} zum Download bereit.</li>
    </ul>
  </Hint>
  <div class="card scroll">
    <h2>Blankoformulare</h2>
    {#if forms.length}
      <table class="reflow">
        <thead>
          <tr>
            <th>Bezeichnung</th>
            <th>Datei</th>
            <th class="num">Größe</th>
            <th class="num">Hochgeladen</th>
            <th>Aktionen</th>
          </tr>
        </thead>
        <tbody>
          {#each forms as f (f.id)}
            <tr>
              <td data-label="Bezeichnung">{f.title}</td>
              <td data-label="Datei" class="wrap">{f.file.name || "Formular.pdf"}</td>
              <td class="num" data-label="Größe">{fileSize(f.file.size)}</td>
              <td class="num" data-label="Hochgeladen">{formatDate(f.uploaded_at)}</td>
              <td class="rowacts" data-label="Aktionen">
                <button type="button" class="act" class:busy={busy === `dl-${f.id}`} disabled={!!busy} title="Herunterladen" aria-label="{f.title} herunterladen" onclick={() => downloadForm(f)}><Icon name="download" /></button>
                <button type="button" class="act" disabled={!!busy} title="Löschen" aria-label="{f.title} löschen" onclick={() => deleteForm(f)}><Icon name="trash" /></button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <p class="empty">Noch keine Blankoformulare hochgeladen.</p>
    {/if}
  </div>

  <form class="card form" onsubmit={uploadForm} novalidate>
    <fieldset>
      <legend>Blankoformular hochladen (PDF)</legend>
      <Field label="Bezeichnung" id="if-title">
        <input id="if-title" type="text" bind:value={formTitle} maxlength="150" autocomplete="off" placeholder="z. B. ÖGK Antrag auf Kostenzuschuss">
      </Field>
      <Field label="PDF-Datei" id="if-file">
        <input bind:this={formInput} id="if-file" type="file" accept="application/pdf,.pdf" onchange={(e) => {
          const f = e.currentTarget.files?.[0] ?? null;
          formFile = f;
          if (f && !formTitle.trim()) formTitle = f.name.replace(/\.pdf$/i, "");
        }}>
      </Field>
    </fieldset>
    <div class="actions">
      <button class="btn" class:busy={busy === "form-up"} disabled={!!busy || !formFile || !formTitle.trim()}>Hochladen</button>
    </div>
  </form>
{:else}
  <Hint>
    <ul>
      <li>Steuert die automatischen Erinnerungen für Kassenanträge und bewilligte Kontingente im Dashboard.</li>
      <li>Der Wert <code>0</code> schaltet die jeweilige Erinnerung aus.</li>
    </ul>
  </Hint>
  <form class="card form" onsubmit={saveReminders} novalidate>
    <fieldset>
      <legend>Antrags-Erinnerungen</legend>
      <Field label="Bewilligungsfreie Sitzungen zu Beginn" id="pr-free" help="Standard in Österreich: 10 Sitzungen (0 bis 100).">
        <input id="pr-free" class="num" type="number" min="0" max="100" step="1" bind:value={freeSessions}>
      </Field>
      <Field label="An Erstantrag erinnern ab Sitzung" id="pr-first" help="Erinnerung, wenn noch kein Antrag angelegt wurde (0 = aus).">
        <input id="pr-first" class="num" type="number" min="0" max="100" step="1" bind:value={firstAppSessions}>
      </Field>
      <Field label="Warnung bei verbleibendem Kontingent (Sitzungen)" id="pr-wsess" help="Erinnerung an Folgeantrag, wenn höchstens so viele Sitzungen übrig sind (0 = aus).">
        <input id="pr-wsess" class="num" type="number" min="0" max="100" step="1" bind:value={warnSessions}>
      </Field>
      <Field label="Warnung vor Ablauf der Bewilligung (Tage)" id="pr-wdays" help="Tage vor „Bewilligung gilt bis“ (0 bis 365, 0 = aus).">
        <input id="pr-wdays" class="num" type="number" min="0" max="365" step="1" bind:value={warnDays}>
      </Field>
      <Field label="Offener Antrag ohne Bescheid (Tage)" id="pr-odays" help="Erinnerung, wenn ein eingereichter Antrag nach so vielen Tagen noch offen ist (0 bis 365, 0 = aus).">
        <input id="pr-odays" class="num" type="number" min="0" max="365" step="1" bind:value={openDays}>
      </Field>
    </fieldset>
    <div class="actions">
      <button class="btn" class:busy={busy === "rem-save"} disabled={!!busy}>Speichern</button>
    </div>
  </form>
{/if}

<Dialog bind:open={tplOpen} big title={tplId ? "Berichtsvorlage bearbeiten" : "Neue Berichtsvorlage"}>
  {#if tplError}<p class="msg error" role="alert">{tplError}</p>{/if}
  <form onsubmit={saveTemplate} novalidate>
    <div class="inline-fields">
      <Field label="Art" id="rt-kind">
        <select id="rt-kind" bind:value={tplKind}>
          {#each KINDS as k (k.value)}
            <option value={k.value}>{k.label}</option>
          {/each}
        </select>
      </Field>
      <Field label="Name der Vorlage" id="rt-name">
        <input id="rt-name" type="text" bind:value={tplName} maxlength="100" autocomplete="off">
      </Field>
    </div>
    <Field label="Dokumenttitel (optional)" id="rt-title">
      <input id="rt-title" type="text" bind:value={tplTitle} maxlength="200" autocomplete="off">
    </Field>
    <Field label="Vorlagentext" id="rt-body">
      <textarea id="rt-body" rows="12" bind:value={tplBody} maxlength="50000"></textarea>
    </Field>
    <div class="actions gap">
      <button class="btn" class:busy={busy === "tpl-save"} disabled={!!busy}>Speichern</button>
      <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (tplOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>
