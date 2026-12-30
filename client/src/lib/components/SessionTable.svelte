<script lang="ts">
  // The session table of the Sitzungen list, also used in the client record (Stefan 2026-12-08: the same columns and
  // actions in both). Rows come filtered, sorted and paged from the page; this only draws them and runs the actions.
  import type { Client, Invoice, Session, SessionField, SessionKind } from "../api";
  import { formatDate, truncate } from "../format";
  import { go, href } from "../router.svelte";
  import type { SortState } from "../sort";
  import { ask } from "../confirm.svelte";
  import { app, core, errorText, remove, save, toast } from "../state.svelte";
  import { plainText } from "../richtext";
  import { kindLabel } from "../kinds";
  import { formatUnits } from "../units";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  import PdfViewer from "./PdfViewer.svelte";
  import SortTh from "./SortTh.svelte";
  import TimeConfirmation from "./TimeConfirmation.svelte";

  let {
    rows, clients = [], kinds, invoices, fields, sort = $bindable(null), showClient = true, empty = "Keine Sitzungen.",
    onchange,
  }: {
    rows: Session[]; clients?: Client[]; kinds: SessionKind[]; invoices: Invoice[]; fields: SessionField[];
    sort?: SortState | null; showClient?: boolean; empty?: string; onchange?: () => void | Promise<void>;
  } = $props();

  let busy = $state("");
  let error = $state("");
  let pdf = $state<{ data: string; invoice: Invoice } | null>(null);
  let pdfOpen = $state(false);

  const byUnits = $derived((app.practice?.session_measure ?? "units") === "units");
  const clientOf = $derived(new Map(clients.map((c) => [c.id, c])));
  const kindOf = $derived(new Map(kinds.map((k) => [k.id, k])));
  const invoiceOf = $derived(new Map(invoices.map((i) => [i.id, i])));
  const required = $derived(fields.filter((f) => f.required));
  const columns = $derived(7 + required.length + (showClient ? 3 : 0));
  const summary = (s: Session) => plainText(s.texts?.find((t) => plainText(t.text))?.text ?? "");
  const STATUS: Record<string, [string, string]> = {
    entwurf: ["Entwurf", ""], offen: ["ausständig", "open"], bezahlt: ["bezahlt", "ok"], bar: ["bezahlt", "ok"],
  };

  async function showPdf(i: Invoice): Promise<void> {
    if (busy) return;
    busy = i.id; error = "";
    try {
      pdf = { data: (await core("invoice_pdf", { id: i.id })).pdf, invoice: i };
      pdfOpen = true;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  /** Deletes a session with its notes and files (Stefan 2026-12-14: easy to find in every session table). A draft
   *  invoice lets go of it; a final invoice stays as it is. */
  async function del(s: Session): Promise<void> {
    if (busy) return;
    const inv = s.invoice_id ? invoiceOf.get(s.invoice_id) : undefined;
    const keep = inv?.number ? ` Die Rechnung ${inv.number} bleibt bestehen.` : "";
    if (!(await ask(`Sitzung vom ${formatDate(s.date)} mit ihren Notizen und Dateien wirklich löschen?${keep}`, "Löschen", true))) return;
    busy = s.id; error = "";
    try {
      await remove("session", s.id);
      toast("Die Sitzung wurde gelöscht.");
      await onchange?.();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  /** The invoice draft from this session, made right away (as on the session page). */
  async function makeInvoice(s: Session): Promise<void> {
    if (busy) return;
    busy = s.id; error = "";
    try {
      const d = await core("invoice_defaults", { client_id: s.client_id, session_id: s.id });
      const inv = await save("invoice", { client_id: s.client_id, session_id: s.id, ...d });
      toast("Rechnungsentwurf erstellt.");
      go(`/rechnungen/${inv.id}`);
    } catch (e) {
      error = errorText(e);
      busy = "";
    }
  }
</script>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="card scroll">
  <table class="reflow sessions">
    <thead><tr>{#if showClient}<SortTh bind:sort key="total" label="Lfd. Nr." num title="Laufende Nummer über alle Sitzungen, die älteste ist 1" />{/if}<SortTh bind:sort key="nr" label="Nr." num title="Laufende Nummer der Sitzung dieser Person" /><SortTh bind:sort key="date" label="Datum" num />
      {#if showClient}<SortTh bind:sort key="last" label="Nachname" /><SortTh bind:sort key="first" label="Vorname" />{/if}
      <SortTh bind:sort key="length" label={byUnits ? "Einheiten" : "Minuten"} num /><SortTh bind:sort key="kind" label="Dienstleistung" /><th>Notiz</th>
      {#each required as f (f.id)}<th class="check" data-tip={`Pflichtfeld „${f.label}“ ausgefüllt?`}>{truncate(f.label, 14)}</th>{/each}
      <SortTh bind:sort key="invoice" label="Rechnung" /><th class="rowacts">Aktionen</th></tr></thead>
    <tbody>
      {#each rows as s (s.id)}
        {@const c = clientOf.get(s.client_id)}
        {@const inv = s.invoice_id ? invoiceOf.get(s.invoice_id) : undefined}
        {@const missing = new Set(s.missing_fields ?? [])}
        {@const nonSitting = s.counts_session === false}
        {@const kindKey = s.kind_key ?? kindOf.get(s.kind_id ?? "")?.key ?? "–"}
        <tr>
          {#if showClient}<td class="num" class:non-sitting={nonSitting} data-label="Lfd. Nr.">{s.total_nr ?? (nonSitting ? kindKey : "–")}</td>{/if}
          <td class="num" class:non-sitting={nonSitting}><a href={href(`/sitzungen/${s.id}`)} title="Sitzung öffnen">{s.nr ?? (nonSitting ? kindKey : "–")}</a></td>
          <td class="num" data-label="Datum"><a href={href(`/sitzungen/${s.id}`)} title="Sitzung öffnen">{formatDate(s.date)}</a></td>
          {#if showClient}
            <td class="fit" data-label="Nachname"><a href={href(`/klienten/${s.client_id}`)}>{c?.last_name ?? ""}</a></td>
            <td data-label="Vorname">{c?.first_name ?? ""}</td>
          {/if}
          <td class="num" class:non-sitting={nonSitting} data-label={byUnits ? "Einheiten" : "Minuten"}>{byUnits ? formatUnits(s.units) : s.minutes ?? ""}</td>
          <td data-label="Dienstleistung">{kindLabel(kindOf.get(s.kind_id ?? ""))}</td>
          <td class="clip" data-label="Notiz">{truncate(summary(s), 90)}</td>
          {#each required as f (f.id)}
            <td class="check" data-label={f.label}>
              {#if missing.has(f.id)}<span class="nope" role="img" aria-label="fehlt" data-tip={`„${f.label}“ fehlt noch`}>✗</span>
              {:else}<span class="yes" role="img" aria-label="ausgefüllt" data-tip={`„${f.label}“ ausgefüllt`}>✓</span>{/if}
            </td>
          {/each}
          <td data-label="Rechnung">
            {#if inv}
              {@const st = STATUS[inv.status ?? "offen"] ?? STATUS.offen}
              <button type="button" class="link" class:busy={busy === inv.id} disabled={!!busy} title="PDF ansehen" onclick={() => showPdf(inv)}>{inv.number ?? "Entwurf"}</button>
              {#if inv.number}<span class="tag {st[1]}">{st[0]}</span>{#if inv.is_overdue}{" "}<span class="tag warn">überfällig</span>{/if}{/if}
            {:else}
              <button type="button" class="link" class:busy={busy === s.id} disabled={!!busy} onclick={() => makeInvoice(s)}>+ Rechnung</button>
            {/if}
          </td>
          <td class="rowacts"><a class="act" href={href(`/sitzungen/${s.id}`)} title="Sitzung öffnen" aria-label="Sitzung vom {formatDate(s.date)} öffnen"><Icon name="search" /></a><a class="act" href={href(`/sitzungen/${s.id}/bearbeiten`)} title="Bearbeiten" aria-label="Sitzung {s.nr ?? kindKey} bearbeiten"><Icon name="edit" /></a><TimeConfirmation session={s} icon /><button type="button" class="act" class:busy={busy === s.id} disabled={!!busy} onclick={() => del(s)} title="Löschen" aria-label="Sitzung vom {formatDate(s.date)} löschen"><Icon name="trash" /></button></td>
        </tr>
      {:else}<tr><td colspan={columns} class="muted">{empty}</td></tr>{/each}
    </tbody>
  </table>
</div>
{#if pdf}
  <Dialog bind:open={pdfOpen} big title={pdf.invoice.number ? `Rechnung ${pdf.invoice.number}` : "Rechnungsentwurf"}>
    <PdfViewer data={pdf.data} />
    <div class="actions gap"><a class="btn secondary" href={href(`/rechnungen/${pdf.invoice.id}`)}>Zur Rechnung</a>
      <button type="button" class="btn" onclick={() => (pdfOpen = false)}>Schließen</button></div>
  </Dialog>
{/if}

<style>
  .check { text-align: center; }
  .yes { color: var(--ok); font-weight: 700; }
  .nope { color: var(--err); font-weight: 700; }
  .non-sitting { color: var(--muted); opacity: .55; }
</style>
