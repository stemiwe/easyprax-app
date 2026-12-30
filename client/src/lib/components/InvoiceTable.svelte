<script lang="ts">
  // The invoice table of the Rechnungen list and the client record (Stefan 2026-12-08: the same columns and actions).
  import type { Invoice } from "../api";
  import { ask } from "../confirm.svelte";
  import { deleteDraft } from "../draft-delete";
  import { euro, formatDate, today } from "../format";
  import { printPdf } from "../pdf";
  import { go, href } from "../router.svelte";
  import { sortRows, type SortState } from "../sort";
  import { core, errorText, term, toast } from "../state.svelte";
  import { INVOICE_KINDS, PAYMENT_METHODS } from "../texts";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  import ListInfo, { pageOf } from "./ListInfo.svelte";
  import SortTh from "./SortTh.svelte";
  import StatusBadge from "./StatusBadge.svelte";

  // info: the row count above the table (and pages of `size` rows; 0 = all); all = rows before filtering.
  // onchange: after a row action (deleted, paid, open again) the page reads its invoices again.
  let { invoices, showClient = true, empty = "Keine Rechnungen.", info = false, all = -1, size = 0, onchange }: {
    invoices: Invoice[]; showClient?: boolean; empty?: string; info?: boolean; all?: number; size?: number;
    onchange?: () => unknown;
  } = $props();

  /** What the "Art" column shows: the session's kind where there is a session, else the invoice kind. */
  const kindText = (i: Invoice) => i.service_label || INVOICE_KINDS[i.kind];

  let busy = $state("");
  let error = $state("");
  let paying = $state<Invoice | null>(null);
  let payOpen = $state(false);
  let paidOn = $state(today());

  async function act(i: Invoice, fn: () => Promise<unknown>, done: string): Promise<void> {
    if (busy) return;
    busy = i.id; error = "";
    try {
      await fn();
      toast(done);
      await onchange?.();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function del(i: Invoice): Promise<void> {
    if (await ask(`Den Rechnungsentwurf vom ${formatDate(i.date)} (${i.client_name}) wirklich löschen?`, "Löschen", true)) {
      if (busy) return;
      busy = i.id; error = "";
      try {
        await deleteDraft(i);
      } catch (e) {
        error = errorText(e);
      } finally {
        busy = "";
        await onchange?.();
      }
    }
  }

  function askPaid(i: Invoice): void {
    paying = i; paidOn = today(); payOpen = true;
  }

  async function markPaid(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    const i = paying;
    payOpen = false;
    if (i) await act(i, () => core("invoice_set_paid", { id: i.id, paid_on: paidOn }), `Rechnung ${i.number} als bezahlt markiert.`);
  }

  async function markOpen(i: Invoice): Promise<void> {
    if (await ask(`Rechnung ${i.number} wieder als unbezahlt (offen) markieren?`, "Als unbezahlt markieren")) {
      await act(i, () => core("invoice_set_paid", { id: i.id, paid_on: null }), `Rechnung ${i.number} ist wieder offen.`);
    }
  }

  async function editLocked(i: Invoice): Promise<void> {
    if (await ask("Abgeschlossene Rechnung bearbeiten?", "Bearbeiten", false, [
      "Nicht erlaubt, wenn die Rechnung schon verschickt oder übergeben wurde.",
      "Ausgedruckte oder gespeicherte Exemplare bitte vernichten.",
      "Die Nummer bleibt, es entsteht ein neues PDF.",
      "Das bisherige PDF bleibt als „Frühere Fassung“ erhalten.",
    ])) go(`/rechnungen/${i.id}/bearbeiten`);
  }

  async function printInv(i: Invoice): Promise<void> {
    if (busy) return;
    busy = `print-${i.id}`; error = "";
    try {
      const p = await core("invoice_pdf", { id: i.id });
      await printPdf(p.pdf);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
  let sort = $state<SortState | null>(null);
  let page = $state(1);
  $effect(() => { void invoices; page = 1; });

  const rows = $derived(sortRows(invoices, sort, (i, key) =>
    key === "number" ? i.number ?? i.provisional_number ?? 0 : key === "date" ? i.date : key === "client" ? i.client_name
      : key === "amount" ? Number(i.amount) : key === "kind" ? kindText(i) : key === "method" ? PAYMENT_METHODS[i.payment_method] ?? ""
      : key === "remarks" ? i.remarks ?? "" : i.status));
  const shown = $derived(info ? pageOf(rows, page, size) : rows);
</script>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if info}<ListInfo total={invoices.length} all={all < 0 ? invoices.length : all} bind:page {size} noun={["Rechnung", "Rechnungen"]} />{/if}

<div class="card scroll">
  <table class="reflow">
    <thead><tr>
      <SortTh bind:sort key="number" label="Nr." /><SortTh bind:sort key="date" label="Datum" num />
      {#if showClient}<SortTh bind:sort key="client" label={term("Klient:in")} />{/if}
      <SortTh bind:sort key="kind" label="Art" /><th class="iconcell"><abbr title="Bemerkungen"><Icon name="note" size={16} /><span class="sr-only">Bemerkungen</span></abbr></th>
      <SortTh bind:sort key="amount" label="Betrag" num /><SortTh bind:sort key="method" label="Zahlungsart" /><SortTh bind:sort key="status" label="Status" />
      <th class="rowacts">Aktionen</th>
    </tr></thead>
    <tbody>
      {#each shown as i (i.id)}
        {@const isStorno = !!i.cancels_id || i.status === "storno"}
        {@const isCancelled = !!i.cancelled_by || i.status === "storniert"}
        <tr class:muted={isCancelled}>
          <td>{#if i.locked}<a href={href(`/rechnungen/${i.id}`)} title="Rechnung öffnen">{i.number}</a>{:else}<a href={href(`/rechnungen/${i.id}`)} title="Rechnung öffnen">Entwurf</a> <span class="provisional">{i.provisional_number}</span>{/if}</td>
          <td class="num" data-label="Datum">{formatDate(i.date)}</td>
          {#if showClient}<td data-label={term("Klient:in")}>{#if i.anonymized}<span class="muted">{i.client_name}</span>{:else}<a href={href(`/klienten/${i.client_id}`)}>{i.client_name}</a>{/if}</td>{/if}
          <td class="art" data-label="Art">{kindText(i)}</td>
          <td class="iconcell" data-label="Bemerkungen">{#if i.remarks?.trim()}<button type="button" class="noteicon" data-tip={i.remarks} aria-label="Bemerkungen: {i.remarks}"><Icon name="note" /></button>{/if}</td>
          <td class="num" data-label="Betrag">{euro(i.amount)}</td>
          <td data-label="Zahlungsart">{PAYMENT_METHODS[i.payment_method] ?? ""}</td>
          <td data-label="Status">
            {#if isStorno}
              <span class="tag warn">Storno</span>{#if i.not_sent} <span class="tag warn">nicht verschickt</span>{/if}
            {:else if isCancelled}
              <span class="tag">Storniert</span>{#if i.not_sent} <span class="tag warn">nicht verschickt</span>{/if}
            {:else}
              <StatusBadge invoice={i} />
            {/if}
          </td>
          <td class="rowacts">
            <a class="act" href={href(`/rechnungen/${i.id}`)} title="Rechnung öffnen" aria-label="Rechnung {i.number ?? 'Entwurf'} öffnen"><Icon name="search" /></a>
            {#if !i.anonymized && !isStorno && !isCancelled}
              {#if !i.locked || i.imported}
                <a class="act" href={href(`/rechnungen/${i.id}/bearbeiten`)} title="Bearbeiten" aria-label="Rechnung {i.number ?? 'Entwurf'} bearbeiten"><Icon name="edit" /></a>
              {:else if !i.sent_at}
                <button type="button" class="act" disabled={!!busy} onclick={() => editLocked(i)} title="Bearbeiten" aria-label="Rechnung {i.number} bearbeiten"><Icon name="edit" /></button>
              {/if}
            {/if}
            {#if !i.anonymized}
              <button type="button" class="act" class:busy={busy === `print-${i.id}`} disabled={!!busy} onclick={() => printInv(i)} title="Drucken" aria-label="Rechnung {i.number ?? 'Entwurf'} drucken"><Icon name="print" /></button>
            {/if}
            {#if i.session_id}
              <a class="act" href={href(`/sitzungen/${i.session_id}`)} title="Zur Sitzung" aria-label="Zur Sitzung der Rechnung {i.number ?? 'Entwurf'}"><Icon name="sessions" /></a>
            {/if}
            {#if !i.locked}
              <button type="button" class="act" class:busy={busy === i.id} disabled={!!busy} onclick={() => del(i)} title="Entwurf löschen" aria-label="Entwurf vom {formatDate(i.date)} löschen"><Icon name="trash" /></button>
            {:else if !isStorno && !isCancelled && !i.cash && !i.paid_on}
              <button type="button" class="act" class:busy={busy === i.id} disabled={!!busy} onclick={() => askPaid(i)} title="Als bezahlt markieren" aria-label="Rechnung {i.number} als bezahlt markieren"><Icon name="paid" /></button>
            {:else if !isStorno && !isCancelled && !i.cash}
              <button type="button" class="act" class:busy={busy === i.id} disabled={!!busy} onclick={() => markOpen(i)} title="Als unbezahlt markieren" aria-label="Rechnung {i.number} als unbezahlt markieren"><Icon name="unpaid" /></button>
            {/if}
          </td>
        </tr>
      {:else}<tr><td colspan={showClient ? 9 : 8} class="muted">{empty}</td></tr>{/each}
    </tbody>
  </table>
</div>

<Dialog bind:open={payOpen} title={paying ? `Rechnung ${paying.number} als bezahlt markieren` : "Als bezahlt markieren"}>
  <form onsubmit={markPaid}>
    <div class="field"><label for="paid-on">Bezahlt am</label>
      <input id="paid-on" type="date" bind:value={paidOn} max={today()} required></div>
    <div class="actions">
      <button class="btn" disabled={!paidOn || paidOn > today()}>Als bezahlt markieren</button>
      <button type="button" class="btn secondary" onclick={() => (payOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

{#if info}<ListInfo total={invoices.length} bind:page {size} noun={["Rechnung", "Rechnungen"]} bottom />{/if}
