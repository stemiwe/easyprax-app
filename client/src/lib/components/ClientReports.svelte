<script lang="ts">
  // Reports & confirmations of a client: prefill from template, edit draft (RichText), preview/print/export PDF,
  // and finalize (locks permanently with immutable stored PDF).
  import type { Commands, Report, ReportKind, ReportTemplate } from "../api";
  import { ask } from "../confirm.svelte";
  import { demo } from "../env";
  import { formatDate, today } from "../format";
  import { loadIcd } from "../icd";
  import { downloadPdf, printPdf } from "../pdf";
  import { core, errorCode, errorText, list, remove, save, toast } from "../state.svelte";
  import Dialog from "./Dialog.svelte";
  import DateInput from "./DateInput.svelte";
  import Field from "./Field.svelte";
  import Hint from "./Hint.svelte";
  import Icon from "./Icon.svelte";
  import PdfViewer from "./PdfViewer.svelte";
  import RichText from "./RichText.svelte";

  let { clientId, clientDiagnosis = "" }: { clientId: string; clientDiagnosis?: string } = $props();

  const KINDS: { value: ReportKind; label: string }[] = [
    { value: "ZB", label: "Zeitbestätigung (Arbeitgeber:in / Schule)" },
    { value: "BB", label: "Behandlungsbestätigung" },
    { value: "BF", label: "Befund / Bericht" },
    { value: "BR", label: "Freier Brief" },
  ];

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let reports = $state<Report[]>([]);
  let templates = $state<ReportTemplate[]>([]);

  // Prefill dialog state
  let prefillOpen = $state(false);
  let prefillTemplateId = $state("");
  let prefillKind = $state<ReportKind>("BF");
  let prefillFrom = $state("");
  let prefillTo = $state("");
  let prefillDay = $state("");
  let prefillTimeFrom = $state("");
  let prefillTimeTo = $state("");
  let prefillError = $state("");

  // Draft editor dialog state
  let editorOpen = $state(false);
  let editId = $state("");
  let editTemplateId = $state<string | null>(null);
  let editKind = $state<ReportKind>("BF");
  let editTitle = $state("");
  let editDate = $state("");
  let editRecipient = $state("");
  let editBody = $state("");
  let editError = $state("");

  // PDF preview dialog state
  let pdfOpen = $state(false);
  let pdfReportId = $state("");
  let pdfTitle = $state("");
  let pdfData = $state("");
  let pdfFilename = $state("");
  let pdfError = $state("");

  const effectiveKind = $derived<ReportKind>(
    (templates.find((t) => t.id === prefillTemplateId)?.kind ?? prefillKind) as ReportKind,
  );

  async function resolveDiagnosisTitles(diagnosis: string): Promise<Record<string, string>> {
    const raw = diagnosis.split(/[,;\s]+/).map((s) => s.trim()).filter(Boolean);
    if (!raw.length) return {};
    try {
      const catalog = await loadIcd();
      const map = new Map(catalog.map(([code, title]) => [code.toUpperCase(), title]));
      const out: Record<string, string> = {};
      for (const code of raw) {
        const up = code.toUpperCase();
        const stripped = up.replace(/[!*+]+$/, "");
        const title = map.get(up) ?? map.get(stripped);
        if (title) {
          out[code] = title;
          if (stripped !== code) out[stripped] = title;
        }
      }
      return out;
    } catch {
      return {};
    }
  }

  async function loadAll(cid: string): Promise<void> {
    loading = true;
    error = "";
    try {
      [reports, templates] = await Promise.all([
        list("report", { client_id: cid }),
        list("report_template"),
      ]);
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void loadAll(clientId);
  });

  function openNew(): void {
    prefillError = "";
    prefillTemplateId = templates[0]?.id ?? "";
    prefillKind = templates[0]?.kind ?? "BF";
    prefillFrom = "";
    prefillTo = "";
    prefillDay = today();
    prefillTimeFrom = "";
    prefillTimeTo = "";
    prefillOpen = true;
  }

  function onTemplateChange(): void {
    const tpl = templates.find((t) => t.id === prefillTemplateId);
    if (tpl) prefillKind = tpl.kind;
  }

  async function runPrefill(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    busy = "prefill";
    prefillError = "";
    try {
      const diagnosis_titles = await resolveDiagnosisTitles(clientDiagnosis);
      const k = effectiveKind;
      const filled = await core("report_prefill", {
        client_id: clientId,
        template_id: prefillTemplateId || null,
        kind: k,
        date: today(),
        from: prefillFrom || null,
        to: prefillTo || null,
        day: k === "ZB" ? prefillDay || null : null,
        time_from: k === "ZB" ? prefillTimeFrom || null : null,
        time_to: k === "ZB" ? prefillTimeTo || null : null,
        status_id: null,
        diagnosis_titles,
      });
      prefillOpen = false;
      editId = "";
      editTemplateId = prefillTemplateId || null;
      editKind = filled.kind;
      editTitle = filled.title;
      editDate = filled.date || today();
      editRecipient = filled.recipient;
      editBody = filled.body;
      editError = "";
      editorOpen = true;
    } catch (e) {
      prefillError = errorText(e);
    } finally {
      busy = "";
    }
  }

  function openDraft(r: Report): void {
    editId = r.id;
    editTemplateId = r.template_id;
    editKind = r.kind;
    editTitle = r.title;
    editDate = r.date;
    editRecipient = r.recipient;
    editBody = r.body;
    editError = "";
    editorOpen = true;
  }

  async function saveDraftInternal(): Promise<Report | null> {
    if (!editDate) {
      editError = "Bitte ein gültiges Datum eingeben.";
      return null;
    }
    const saved = await save(
      "report",
      {
        client_id: clientId,
        template_id: editTemplateId,
        kind: editKind,
        title: editTitle,
        date: editDate,
        recipient: editRecipient,
        body: editBody,
      },
      editId || undefined,
    );
    editId = saved.id;
    await loadAll(clientId);
    return saved;
  }

  async function saveDraft(ev?: SubmitEvent): Promise<void> {
    ev?.preventDefault();
    if (busy) return;
    busy = "save";
    editError = "";
    try {
      const saved = await saveDraftInternal();
      if (saved) toast("Entwurf gespeichert.");
    } catch (e) {
      editError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function previewFromEditor(): Promise<void> {
    if (busy) return;
    busy = "preview";
    editError = "";
    try {
      const saved = await saveDraftInternal();
      if (!saved) return;
      await openPdf(saved);
    } catch (e) {
      editError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function finalizeReport(r?: Report): Promise<void> {
    if (busy) return;
    const ok = await ask(
      "Bericht jetzt abschließen und sperren?",
      "Abschließen & sperren",
      false,
      [
        "Das PDF wird fest bei der Person gespeichert.",
        "Abgeschlossene Berichte können danach nicht mehr geändert oder gelöscht werden.",
      ],
    );
    if (!ok) return;
    busy = "finalize";
    editError = "";
    error = "";
    try {
      let targetId = r?.id ?? editId;
      if (!r) {
        const saved = await saveDraftInternal();
        if (!saved) return;
        targetId = saved.id;
      }
      await core("report_finalize", { id: targetId });
      editorOpen = false;
      toast("Bericht abgeschlossen und gesperrt.");
      await loadAll(clientId);
    } catch (e) {
      if (r) error = errorText(e);
      else editError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteDraft(r: Report): Promise<void> {
    if (busy) return;
    if (!(await ask(`Entwurf „${r.label || r.title || "Bericht"}“ wirklich löschen?`, "Löschen", true))) return;
    busy = r.id;
    error = "";
    try {
      await remove("report", r.id);
      if (editId === r.id) editorOpen = false;
      toast("Entwurf gelöscht.");
      await loadAll(clientId);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function openPdf(r: Report): Promise<void> {
    if (busy && busy !== "preview") return;
    const prevBusy = busy;
    if (!prevBusy) busy = `pdf-${r.id}`;
    error = "";
    pdfError = "";
    try {
      const res = await core("report_pdf", { id: r.id });
      pdfReportId = r.id;
      pdfTitle = `${r.label || r.title || "Bericht"} · ${formatDate(r.date)}`;
      pdfData = res.pdf;
      pdfFilename = res.filename;
      pdfOpen = true;
    } catch (e) {
      error = errorText(e);
    } finally {
      if (!prevBusy) busy = "";
    }
  }

  async function exportReport(id: string, filename?: string, cachedPdf?: string): Promise<void> {
    if (busy) return;
    busy = `exp-${id}`;
    error = "";
    pdfError = "";
    try {
      if (demo) {
        const res = cachedPdf && filename ? { pdf: cachedPdf, filename } : await core("report_pdf", { id });
        downloadPdf(res.pdf, res.filename);
        toast("PDF wird heruntergeladen.");
      } else {
        const name = filename || (await core("report_pdf", { id })).filename;
        const args: Commands["report_export"]["args"] & { path?: string } = { id, filename: name };
        if (import.meta.env.VITE_CORE_BRIDGE) {
          args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${name}`;
        }
        await core("report_export", args);
        toast("PDF gespeichert.");
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") {
        const msg = errorText(e);
        if (pdfOpen) pdfError = msg;
        else error = msg;
      }
    } finally {
      busy = "";
    }
  }

  async function printReport(r?: Report): Promise<void> {
    if (busy) return;
    busy = r ? `print-${r.id}` : "print";
    error = "";
    pdfError = "";
    try {
      const data = r ? (await core("report_pdf", { id: r.id })).pdf : pdfData;
      await printPdf(data);
    } catch (e) {
      const msg = errorText(e);
      if (pdfOpen) pdfError = msg;
      else error = msg;
    } finally {
      busy = "";
    }
  }
</script>

<div class="row">
  <h2>Berichte &amp; Bestätigungen</h2>
  <span><button type="button" class="btn small" onclick={openNew} disabled={!!busy}>+ Neuer Bericht</button></span>
</div>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}

<div class="card scroll">
  {#if loading}
    <p class="muted busy">Wird geladen</p>
  {:else if reports.length}
    <table class="reflow">
      <thead>
        <tr>
          <th class="num">Datum</th>
          <th>Art</th>
          <th>Titel</th>
          <th>Status</th>
          <th>Aktionen</th>
        </tr>
      </thead>
      <tbody>
        {#each reports as r (r.id)}
          <tr>
            <td class="num" data-label="Datum">{formatDate(r.date)}</td>
            <td data-label="Art">{r.kind_label ?? r.kind}</td>
            <td data-label="Titel" class="wrap">
              {#if r.locked}
                <button type="button" class="link" onclick={() => openPdf(r)}>{r.label || r.title || "Bericht"}</button>
              {:else}
                <button type="button" class="link" onclick={() => openDraft(r)}>{r.label || r.title || "Entwurf"}</button>
              {/if}
            </td>
            <td data-label="Status">
              {#if r.locked}
                <span class="tag ok">abgeschlossen</span>
              {:else}
                <span class="tag draft">Entwurf</span>
              {/if}
            </td>
            <td class="rowacts" data-label="Aktionen">
              {#if r.locked}
                <button type="button" class="btn small secondary" class:busy={busy === `pdf-${r.id}`} disabled={!!busy} onclick={() => openPdf(r)}>PDF anzeigen</button>
                <button type="button" class="btn small secondary" class:busy={busy === `exp-${r.id}`} disabled={!!busy} onclick={() => exportReport(r.id)}>PDF speichern</button>
                <button type="button" class="btn small secondary" class:busy={busy === `print-${r.id}`} disabled={!!busy} onclick={() => printReport(r)}>Drucken</button>
              {:else}
                <button type="button" class="btn small secondary" disabled={!!busy} onclick={() => openDraft(r)}>Bearbeiten</button>
                <button type="button" class="btn small secondary" class:busy={busy === `pdf-${r.id}`} disabled={!!busy} onclick={() => openPdf(r)}>Vorschau (PDF)</button>
                <button type="button" class="btn small" disabled={!!busy} onclick={() => finalizeReport(r)}>Abschließen &amp; sperren</button>
                <button type="button" class="act" disabled={!!busy} title="Entwurf löschen" aria-label="Entwurf löschen" onclick={() => deleteDraft(r)}><Icon name="trash" /></button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else}
    <p class="empty">Noch keine Berichte oder Bestätigungen.</p>
  {/if}
</div>

<Dialog bind:open={prefillOpen} title="Neuer Bericht">
  {#if prefillError}<p class="msg error" role="alert">{prefillError}</p>{/if}
  <Hint>
    <ul>
      <li>Wählen Sie eine Vorlage: Platzhalter werden automatisch mit den gespeicherten Daten gefüllt.</li>
      <li>Den fertigen Text können Sie danach noch frei bearbeiten, bevor Sie ihn als PDF abschließen.</li>
    </ul>
  </Hint>
  <form onsubmit={runPrefill} novalidate>
    <Field label="Vorlage" id="rep-tpl">
      <select id="rep-tpl" bind:value={prefillTemplateId} onchange={onTemplateChange}>
        {#each templates as t (t.id)}
          <option value={t.id}>{t.name} ({t.kind_label ?? t.kind})</option>
        {/each}
        <option value="">– Ohne Vorlage (leer) –</option>
      </select>
    </Field>
    {#if !prefillTemplateId}
      <Field label="Art" id="rep-kind">
        <select id="rep-kind" bind:value={prefillKind}>
          {#each KINDS as k (k.value)}
            <option value={k.value}>{k.label}</option>
          {/each}
        </select>
      </Field>
    {/if}
    {#if effectiveKind === "ZB"}
      <div class="inline-fields">
        <Field label="Termindatum (optional)" id="rep-day">
          <DateInput id="rep-day" bind:value={prefillDay} />
        </Field>
        <Field label="Von (optional)" id="rep-tfrom">
          <input id="rep-tfrom" type="time" bind:value={prefillTimeFrom}>
        </Field>
        <Field label="Bis (optional)" id="rep-tto">
          <input id="rep-tto" type="time" bind:value={prefillTimeTo}>
        </Field>
      </div>
    {:else}
      <div class="inline-fields">
        <Field label="Zeitraum von (optional)" id="rep-from">
          <DateInput id="rep-from" bind:value={prefillFrom} />
        </Field>
        <Field label="Zeitraum bis (optional)" id="rep-to">
          <DateInput id="rep-to" bind:value={prefillTo} />
        </Field>
      </div>
    {/if}
    <div class="actions gap">
      <button class="btn" class:busy={busy === "prefill"} disabled={!!busy}>Vorlage füllen</button>
      <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (prefillOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={editorOpen} big title={editId ? "Bericht-Entwurf bearbeiten" : "Neuer Bericht (Entwurf)"}>
  {#if editError}<p class="msg error" role="alert">{editError}</p>{/if}
  <form onsubmit={saveDraft} novalidate>
    <div class="inline-fields">
      <Field label="Art" id="re-kind">
        <select id="re-kind" bind:value={editKind}>
          {#each KINDS as k (k.value)}
            <option value={k.value}>{k.label}</option>
          {/each}
        </select>
      </Field>
      <Field label="Datum" id="re-date">
        <DateInput id="re-date" bind:value={editDate} />
      </Field>
    </div>
    <Field label="Titel" id="re-title">
      <input id="re-title" type="text" bind:value={editTitle} maxlength="200" autocomplete="off">
    </Field>
    <Field label="Empfänger:in (optional)" id="re-recip">
      <textarea id="re-recip" rows="3" bind:value={editRecipient} maxlength="2000"></textarea>
    </Field>
    <Field label="Text" id="re-body">
      <RichText id="re-body" label="Berichtstext" bind:value={editBody} rows={14} lists full />
    </Field>
    <div class="actions gap">
      <button class="btn" class:busy={busy === "save"} disabled={!!busy}>Entwurf speichern</button>
      <button type="button" class="btn secondary" class:busy={busy === "preview"} disabled={!!busy} onclick={previewFromEditor}>Vorschau (PDF)</button>
      <button type="button" class="btn secondary" class:busy={busy === "finalize"} disabled={!!busy} onclick={() => finalizeReport()}>Abschließen &amp; sperren</button>
      {#if editId}
        <button type="button" class="btn danger" disabled={!!busy} onclick={() => {
          const found = reports.find((x) => x.id === editId);
          if (found) void deleteDraft(found);
        }}>Löschen</button>
      {/if}
      <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (editorOpen = false)}>Schließen</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={pdfOpen} big title={pdfTitle || "Bericht-Vorschau"}>
  {#if pdfError}<p class="msg error" role="alert">{pdfError}</p>{/if}
  {#if pdfData}
    <PdfViewer data={pdfData} />
  {/if}
  <div class="actions gap">
    <button type="button" class="btn" class:busy={busy === `exp-${pdfReportId}`} disabled={!!busy || !pdfReportId} onclick={() => exportReport(pdfReportId, pdfFilename, pdfData)}>PDF speichern</button>
    <button type="button" class="btn secondary" class:busy={busy === "print"} disabled={!!busy || !pdfData} onclick={() => printReport()}>Drucken</button>
    <button type="button" class="btn secondary" onclick={() => (pdfOpen = false)}>Schließen</button>
  </div>
</Dialog>
