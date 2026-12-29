<script lang="ts">
  // Leistungsnachweis modal: date range, all sessions vs. counting treatments, optional insurer variant (with diagnosis & summary),
  // PDF preview, print, and export (with VITE_CORE_BRIDGE support).
  import type { Commands } from "../api";
  import { demo } from "../env";
  import { loadIcd } from "../icd";
  import { downloadPdf, printPdf } from "../pdf";
  import { core, errorCode, errorText, toast } from "../state.svelte";
  import DateInput from "./DateInput.svelte";
  import Dialog from "./Dialog.svelte";
  import Field from "./Field.svelte";
  import Hint from "./Hint.svelte";
  import PdfViewer from "./PdfViewer.svelte";

  let { open = $bindable(false), clientId, clientDiagnosis = "" }: {
    open?: boolean; clientId: string; clientDiagnosis?: string;
  } = $props();

  let from = $state("");
  let to = $state("");
  let allSessions = $state(false);
  let insurer = $state(false);
  let busy = $state("");
  let error = $state("");
  let pdf = $state("");
  let filename = $state("");
  let count = $state<number | null>(null);

  $effect(() => {
    if (open) {
      error = "";
      pdf = "";
      filename = "";
      count = null;
    }
  });

  async function resolveDiagnosisTitles(diag: string): Promise<Record<string, string>> {
    const raw = diag.split(/[,;\s]+/).map((s) => s.trim()).filter(Boolean);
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

  async function buildPreview(): Promise<{ pdf: string; filename: string; count: number } | null> {
    const diagnosis_titles = insurer ? await resolveDiagnosisTitles(clientDiagnosis) : {};
    const res = await core("client_statement_pdf", {
      client_id: clientId,
      from: from || null,
      to: to || null,
      all_sessions: allSessions,
      insurer,
      diagnosis_titles,
    });
    pdf = res.pdf;
    filename = res.filename;
    count = res.count;
    return res;
  }

  async function preview(): Promise<void> {
    if (busy) return;
    busy = "preview";
    error = "";
    try {
      await buildPreview();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function print(): Promise<void> {
    if (busy) return;
    busy = "print";
    error = "";
    try {
      const res = pdf ? { pdf } : await buildPreview();
      if (res) await printPdf(res.pdf);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function savePdf(): Promise<void> {
    if (busy) return;
    busy = "export";
    error = "";
    try {
      if (demo) {
        const res = pdf && filename ? { pdf, filename, count: count ?? 0 } : await buildPreview();
        if (res) {
          downloadPdf(res.pdf, res.filename);
          toast("PDF wird heruntergeladen.");
        }
      } else {
        const diagnosis_titles = insurer ? await resolveDiagnosisTitles(clientDiagnosis) : {};
        const name = filename || `Leistungsnachweis.pdf`;
        const args: Commands["client_statement_export"]["args"] & { path?: string } = {
          client_id: clientId,
          from: from || null,
          to: to || null,
          all_sessions: allSessions,
          insurer,
          diagnosis_titles,
          filename: name,
        };
        if (import.meta.env.VITE_CORE_BRIDGE) {
          args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${name}`;
        }
        const res = await core("client_statement_export", args);
        count = res.count;
        toast(`Leistungsnachweis gespeichert (${res.count} Sitzungen).`);
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<Dialog bind:open big={!!pdf} title="Leistungsnachweis">
  {#if error}<p class="msg error" role="alert">{error}</p>{/if}
  <Hint>
    <ul>
      <li>Listet die stattgefundenen Sitzungen ohne Beträge auf.</li>
      <li>Die Krankenkassen-Variante ergänzt ICD-10-Diagnosen und eine Übersicht für die Bewilligung.</li>
    </ul>
  </Hint>
  <div class="inline-fields">
    <Field label="Von (optional)" id="st-from">
      <DateInput id="st-from" bind:value={from} />
    </Field>
    <Field label="Bis (optional)" id="st-to">
      <DateInput id="st-to" bind:value={to} />
    </Field>
  </div>
  <Field label="Alle Sitzungen (auch nicht als Behandlung gezählte)" check>
    <input type="checkbox" bind:checked={allSessions} onchange={() => { pdf = ""; }}>
  </Field>
  <Field label="Variante für Krankenkasse (mit Diagnose & Übersicht)" check>
    <input type="checkbox" bind:checked={insurer} onchange={() => { pdf = ""; }}>
  </Field>

  {#if count !== null}
    <p class="muted">Enthält <strong class="num">{count}</strong> {count === 1 ? "Sitzung" : "Sitzungen"}.</p>
  {/if}
  {#if pdf}
    <PdfViewer data={pdf} />
  {/if}

  <div class="actions gap">
    <button type="button" class="btn secondary" class:busy={busy === "preview"} disabled={!!busy} onclick={preview}>Vorschau</button>
    <button type="button" class="btn secondary" class:busy={busy === "print"} disabled={!!busy} onclick={print}>Drucken</button>
    <button type="button" class="btn" class:busy={busy === "export"} disabled={!!busy} onclick={savePdf}>PDF speichern</button>
    <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (open = false)}>Schließen</button>
  </div>
</Dialog>
