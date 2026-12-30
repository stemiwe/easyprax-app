<script lang="ts">
  import type { Invoice } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { deleteDraft } from "../lib/draft-delete";
  import { euro, formatDate, formatMoney, sumMoney, today } from "../lib/format";
  import { printPdf } from "../lib/pdf";
  import { go, href } from "../lib/router.svelte";
  import { sortRows, type SortState } from "../lib/sort";
  import { app, core, errorText, list, term, toast } from "../lib/state.svelte";
  import { currentYear, inYear, yearOptions } from "../lib/year";
  import { INVOICE_KINDS, PAYMENT_METHODS } from "../lib/texts";
  import Dialog from "../lib/components/Dialog.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import ListHead from "../lib/components/ListHead.svelte";
  import ListInfo, { pageOf } from "../lib/components/ListInfo.svelte";
  import SortTh from "../lib/components/SortTh.svelte";
  import StatusBadge from "../lib/components/StatusBadge.svelte";

  // Old links (/rechnungen/entwuerfe, /rechnungen/ueberfaellig) open the list with that status filter.
  let { tab = "liste" }: { tab?: string } = $props();

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let invoices = $state<Invoice[]>([]);
  // Filters (Stefan 2026-12-07, instead of the pills): number, date, client and amount contain the typed text.
  let fNumber = $state("");
  let fDate = $state("");
  let fClient = $state("");
  // svelte-ignore state_referenced_locally (the page is created anew for every route)
  let fStatus = $state(tab === "entwuerfe" ? "entwurf" : tab === "ueberfaellig" ? "ueberfaellig" : "");
  // "Art" is the session's kind where there is a session, else the invoice kind (as the column shows it).
  let fKind = $state("");
  const kindText = (i: Invoice) => i.service_label || INVOICE_KINDS[i.kind];
  const kindOptions = $derived([...new Set(invoices.map(kindText))].sort((a, b) => a.localeCompare(b, "de")));
  let fAmount = $state("");
  let fMethod = $state("");
  // Jahr (Stefan 2026-12-08): the current year by default, "" = Alle.
  let fYear = $state(currentYear());
  const years = $derived(yearOptions(invoices.map((i) => i.date)));

  let paying = $state<Invoice | null>(null);
  let payOpen = $state(false);
  let paidOn = $state(today());
  let sort = $state<SortState | null>(null);
  let page = $state(1);

  const formatVat = (tenths: number): string => {
    const t = Math.max(0, Math.round(tenths || 0));
    return t % 10 === 0 ? String(t / 10) : (t / 10).toFixed(1).replace(".", ",");
  };

  async function loadAll(): Promise<void> {
    try {
      invoices = await list("invoice");
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  const STATUS: [string, string][] = [
    ["offen", "offen"],
    ["ueberfaellig", "überfällig"],
    ["bezahlt", "bezahlt"],
    ["storno", "Storno"],
    ["storniert", "Storniert"],
    ["entwurf", "Entwurf"],
  ];
  const low = (t: string) => t.toLocaleLowerCase("de");
  const anyFilter = $derived(!!(fNumber || fDate || fClient || fStatus || fKind || fAmount || fMethod));

  const shown = $derived.by(() => {
    const n = low(fNumber.trim()), d = fDate.trim(), c = low(fClient.trim()), a = fAmount.trim().replace(/\s|€/g, "");
    return invoices.filter((i) => {
      if (!inYear(i.date, fYear)) return false;
      if (n && !(i.number ? String(i.number).includes(n) : "entwurf".includes(n) || String(i.provisional_number ?? "").includes(n))) return false;
      if (d && !formatDate(i.date).includes(d) && !i.date.includes(d)) return false;
      if (c && !low(i.client_name ?? "").includes(c) && !low((i.client_name ?? "").split(" ").reverse().join(" ")).includes(c)) return false;
      if (fKind && kindText(i) !== fKind) return false;
      if (a && !formatMoney(i.amount).includes(a) && !formatMoney(i.amount).replace(/\./g, "").includes(a) && !i.amount.includes(a)) return false;
      if (fMethod && i.payment_method !== fMethod) return false;
      // Overdue invoices are open too: "offen" lists them, "überfällig" only them.
      if (fStatus && (fStatus === "ueberfaellig" ? !i.is_overdue
        : fStatus === "bezahlt" ? i.status !== "bezahlt" && i.status !== "bar" : i.status !== fStatus)) return false;
      return true;
    });
  });

  const hasVat = $derived(shown.some((i) => (i.vat_rate ?? 0) > 0));
  const pageSize = $derived(app.practice?.page_size_invoices ?? 100);
  $effect(() => { void shown; page = 1; });

  const sorted = $derived(sortRows(shown, sort, (i, key) =>
    key === "number" ? i.number ?? i.provisional_number ?? 0
      : key === "date" ? i.date
      : key === "client" ? i.client_name
      : key === "amount" ? Number(i.amount)
      : key === "vat" ? Number(i.vat ?? 0)
      : key === "kind" ? kindText(i)
      : key === "method" ? PAYMENT_METHODS[i.payment_method] ?? ""
      : key === "remarks" ? i.remarks ?? ""
      : i.status));
  const paged = $derived(pageOf(sorted, page, pageSize));

  async function act(i: Invoice, fn: () => Promise<unknown>, done: string): Promise<void> {
    if (busy) return;
    busy = i.id; error = "";
    try {
      await fn();
      toast(done);
      await loadAll();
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
        await loadAll();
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
</script>

<ListHead title="Rechnungen" settings="/einstellungen/rechnungen" />
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="filters wide" role="search">
  <select bind:value={fYear} aria-label="Jahr" class="f-narrow"><option value="">alle Jahre</option>{#each years as y (y)}<option value={y}>{y}</option>{/each}</select>
  <input type="search" bind:value={fNumber} placeholder="Nr. …" aria-label="Nummer enthält" autocomplete="off" class="f-narrow">
  <input type="search" bind:value={fDate} placeholder="Datum …" aria-label="Datum enthält" autocomplete="off" class="f-date">
  <input type="search" bind:value={fClient} placeholder={term("Klient:in …")} aria-label={term("Klient:in enthält")} autocomplete="off">
  <select bind:value={fKind} aria-label="Art"><option value="">alle Arten</option>{#each kindOptions as k (k)}<option value={k}>{k}</option>{/each}</select>
  <input type="search" bind:value={fAmount} placeholder="Betrag …" aria-label="Betrag enthält" autocomplete="off" inputmode="decimal" class="f-date">
  <select bind:value={fMethod} aria-label="Zahlungsart"><option value="">alle Zahlungsarten</option>{#each Object.entries(PAYMENT_METHODS) as [k, label] (k)}<option value={k}>{label}</option>{/each}</select>
  <select bind:value={fStatus} aria-label="Status"><option value="">alle Status</option>{#each STATUS as [k, label] (k)}<option value={k}>{label}</option>{/each}</select>
  {#if anyFilter}<button type="button" class="link" onclick={() => { fNumber = ""; fDate = ""; fClient = ""; fKind = ""; fAmount = ""; fMethod = ""; fStatus = ""; }}>Filter löschen</button>{/if}
</div>
{#if fStatus === "entwurf"}<p class="muted">Entwürfe haben noch keine endgültige Nummer; die graue Nummer ist die, die sie jetzt bekämen.</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else}
  <ListInfo total={shown.length} all={invoices.length} bind:page size={pageSize} noun={["Rechnung", "Rechnungen"]} />
  <div class="card scroll">
    <table class="reflow">
      <thead><tr>
        <SortTh bind:sort key="number" label="Nr." />
        <SortTh bind:sort key="date" label="Datum" num />
        <SortTh bind:sort key="client" label={term("Klient:in")} />
        <SortTh bind:sort key="kind" label="Art" />
        <th class="iconcell"><abbr title="Bemerkungen"><Icon name="note" size={16} /><span class="sr-only">Bemerkungen</span></abbr></th>
        <SortTh bind:sort key="amount" label="Betrag" num />
        {#if hasVat}<SortTh bind:sort key="vat" label="USt" num />{/if}
        <SortTh bind:sort key="method" label="Zahlungsart" />
        <SortTh bind:sort key="status" label="Status" />
        <th class="rowacts">Aktionen</th>
      </tr></thead>
      <tbody>
        {#each paged as i (i.id)}
          {@const isStorno = !!i.cancels_id || i.status === "storno"}
          {@const isCancelled = !!i.cancelled_by || i.status === "storniert"}
          <tr class:muted={isCancelled}>
            <td data-label="Nr.">{#if i.locked}<a href={href(`/rechnungen/${i.id}`)} title="Rechnung öffnen">{i.number}</a>{:else}<a href={href(`/rechnungen/${i.id}`)} title="Rechnung öffnen">Entwurf</a> <span class="provisional">{i.provisional_number}</span>{/if}</td>
            <td class="num" data-label="Datum">{formatDate(i.date)}</td>
            <td data-label={term("Klient:in")}>{#if i.anonymized}<span class="muted">{i.client_name}</span>{:else}<a href={href(`/klienten/${i.client_id}`)}>{i.client_name}</a>{/if}</td>
            <td class="art" data-label="Art">{kindText(i)}</td>
            <td class="iconcell" data-label="Bemerkungen">{#if i.remarks?.trim()}<button type="button" class="noteicon" data-tip={i.remarks} aria-label="Bemerkungen: {i.remarks}"><Icon name="note" /></button>{/if}</td>
            <td class="num" data-label="Betrag">{euro(i.amount)}</td>
            {#if hasVat}
              <td class="num" data-label="USt">{#if (i.vat_rate ?? 0) > 0}{formatVat(i.vat_rate)} % ({euro(i.vat)}){:else}–{/if}</td>
            {/if}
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
            <td class="rowacts" data-label="Aktionen">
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
        {:else}
          <tr><td colspan={hasVat ? 10 : 9} class="muted">{anyFilter ? "Keine Rechnungen zu diesen Filtern." : "Keine Rechnungen."}</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
  <ListInfo total={shown.length} bind:page size={pageSize} noun={["Rechnung", "Rechnungen"]} bottom />
  {#if shown.length}<p class="muted">Summe {euro(sumMoney(shown.map((i) => i.amount)))}</p>{/if}
  <div class="actions pagebar">
    <a class="btn" href={href("/rechnungen/neu")}><Icon name="plus" size={16} /> Rechnung ohne Sitzung anlegen</a>
    <a class="btn secondary" href={href("/rechnungen/zahlungen")}><Icon name="download" size={16} /> Zahlungen importieren</a>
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
{/if}
