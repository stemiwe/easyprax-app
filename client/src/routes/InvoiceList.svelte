<script lang="ts">
  import type { Invoice } from "../lib/api";
  import { euro, formatDate, formatMoney, sumMoney } from "../lib/format";
  import { href } from "../lib/router.svelte";
  import { app, errorText, list, term } from "../lib/state.svelte";
  import { currentYear, inYear, yearOptions } from "../lib/year";
  import { INVOICE_KINDS, PAYMENT_METHODS } from "../lib/texts";
  import InvoiceTable from "../lib/components/InvoiceTable.svelte";
  import ListHead from "../lib/components/ListHead.svelte";

  // Old links (/rechnungen/entwuerfe, /rechnungen/ueberfaellig) open the list with that status filter.
  let { tab = "liste" }: { tab?: string } = $props();

  let loading = $state(true);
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

  const STATUS: [string, string][] = [["entwurf", "Entwurf"], ["offen", "offen"], ["ueberfaellig", "überfällig"], ["bezahlt", "bezahlt"]];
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
</script>

<ListHead title="Rechnungen" newHref={href("/rechnungen/neu")} newLabel="Rechnung ohne Sitzung anlegen" settings="/einstellungen/rechnungen" />
<p class="payment-link"><a href={href("/rechnungen/zahlungen")}>Zahlungen aus dem Bankexport importieren …</a></p>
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
  <InvoiceTable invoices={shown} info all={invoices.length} onchange={loadAll} size={app.practice?.page_size_invoices ?? 100}
    empty={anyFilter ? "Keine Rechnungen zu diesen Filtern." : "Keine Rechnungen."} />
  {#if shown.length}<p class="muted">Summe {euro(sumMoney(shown.map((i) => i.amount)))}</p>{/if}
{/if}
