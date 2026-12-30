<script lang="ts">
  import type { Client, Invoice, Session, SessionField, SessionKind } from "../lib/api";
  import { formatDate } from "../lib/format";
  import { href, route } from "../lib/router.svelte";
  import { sortRows, type SortState } from "../lib/sort";
  import { app, errorText, list, term } from "../lib/state.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import ListHead from "../lib/components/ListHead.svelte";
  import SessionTable from "../lib/components/SessionTable.svelte";
  import { plainText } from "../lib/richtext";
  import { currentYear, inYear, yearOptions } from "../lib/year";
  import { kindLabel } from "../lib/kinds";
  import ListInfo, { pageOf } from "../lib/components/ListInfo.svelte";

  let loading = $state(true);
  let error = $state("");
  let sessions = $state<Session[]>([]);
  let clients = $state<Client[]>([]);
  let kinds = $state<SessionKind[]>([]);
  let invoices = $state<Invoice[]>([]);
  let fields = $state<SessionField[]>([]);
  let sort = $state<SortState | null>(null);
  const clientId = route.query.get("klient") ?? "";
  // Filters (Stefan 2026-12-07): date and client contain the typed text, kind from a list, notes contain the text.
  let fDate = $state("");
  let fClient = $state("");
  let fKind = $state("");
  let fNote = $state("");
  let fInvoice = $state(route.query.get("rechnung") ?? "");
  // Documentation (Stefan 2026-12-08): "unvollständig" = a required session field is still empty.
  let fDoc = $state(route.query.get("doku") ?? "");
  // Jahr (Stefan 2026-12-08): the current year by default ("" = Alle); a link for one client shows all years.
  let fYear = $state(clientId ? "" : currentYear());
  const years = $derived(yearOptions(sessions.map((s) => s.date)));

  async function loadAll(): Promise<void> {
    try {
      [sessions, clients, kinds, invoices, fields] = await Promise.all([list("session"), list("client"), list("session_kind"), list("invoice"), list("session_field")]);
      const c = clients.find((x) => x.id === clientId);
      if (c) fClient = `${c.last_name} ${c.first_name}`;
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  const byUnits = $derived((app.practice?.session_measure ?? "units") === "units");
  const clientOf = $derived(new Map(clients.map((c) => [c.id, c])));
  const kindOf = $derived(new Map(kinds.map((k) => [k.id, k])));
  const invoiceOf = $derived(new Map(invoices.map((i) => [i.id, i])));
  const anyRequired = $derived(fields.some((f) => f.required));
  const statusOf = (s: Session) => { const i = s.invoice_id ? invoiceOf.get(s.invoice_id) : undefined; return i ? i.status ?? "offen" : "ohne"; };
  const low = (t: string) => t.toLocaleLowerCase("de");

  const filtered = $derived.by(() => {
    const d = fDate.trim(), c = low(fClient.trim()), n = low(fNote.trim());
    return sessions.filter((s) => {
      if (!inYear(s.date, fYear)) return false;
      const cl = clientOf.get(s.client_id);
      if (d && !formatDate(s.date).includes(d) && !s.date.includes(d)) return false;
      if (c && !(cl && (low(`${cl.last_name} ${cl.first_name}`).includes(c) || low(`${cl.first_name} ${cl.last_name}`).includes(c) || low(cl.kuerzel).includes(c)))) return false;
      if (fKind && (fKind === "-" ? !!s.kind_id && kindOf.has(s.kind_id) : s.kind_id !== fKind)) return false;
      if (n && !(s.texts ?? []).some((t) => low(plainText(t.text)).includes(n))) return false;
      if (fInvoice) {
        const st = statusOf(s);
        const overdue = !!(s.invoice_id && invoiceOf.get(s.invoice_id)?.is_overdue);
        if (fInvoice === "bezahlt" ? st !== "bezahlt" && st !== "bar" : fInvoice === "ueberfaellig" ? !overdue : st !== fInvoice) return false;
      }
      if (fDoc && (fDoc === "offen") !== !!s.missing_fields?.length) return false;
      return true;
    });
  });
  const rows = $derived(sortRows(filtered, sort, (s, key) =>
    key === "date" ? s.date : key === "nr" ? s.nr : key === "total" ? s.total_nr : key === "last" ? clientOf.get(s.client_id)?.last_name : key === "first" ? clientOf.get(s.client_id)?.first_name
      : key === "length" ? (byUnits ? s.units : s.minutes) : key === "invoice" ? (s.invoice_id ? invoiceOf.get(s.invoice_id)?.number ?? 0 : -1)
      : kindLabel(kindOf.get(s.kind_id ?? ""))));
  const anyFilter = $derived(!!(fDate || fClient || fKind || fNote || fInvoice || fDoc));
  let page = $state(1);
  $effect(() => { void rows; page = 1; });
  const size = $derived(app.practice?.page_size_sessions ?? 100);
  const pageRows = $derived(pageOf(rows, page, size));
</script>

<ListHead title="Sitzungen" settings="/einstellungen/sitzungen" />
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="filters wide" role="search">
  <select bind:value={fYear} aria-label="Jahr" class="f-narrow"><option value="">alle Jahre</option>{#each years as y (y)}<option value={y}>{y}</option>{/each}</select>
  <input type="search" bind:value={fDate} placeholder="Datum …" aria-label="Datum enthält" autocomplete="off" class="f-date">
  <input type="search" bind:value={fClient} placeholder={term("Klient:in …")} aria-label={term("Klient:in enthält (Nachname, Vorname oder Kürzel)")} autocomplete="off">
  <select bind:value={fKind} aria-label="Dienstleistung"><option value="">alle Dienstleistungen</option>{#each kinds as k (k.id)}<option value={k.id}>{kindLabel(k)}</option>{/each}<option value="-">ohne Dienstleistung</option></select>
  <input type="search" bind:value={fNote} placeholder="Notiz enthält …" aria-label="Notiz enthält" autocomplete="off">
  <select bind:value={fInvoice} aria-label="Rechnung"><option value="">alle Rechnungen</option><option value="ohne">ohne Rechnung</option><option value="entwurf">Entwurf</option>
    <option value="offen">ausständig</option><option value="ueberfaellig">überfällig</option><option value="bezahlt">bezahlt</option></select>
  {#if anyRequired}<select bind:value={fDoc} aria-label="Dokumentation"><option value="">alle Dokumentationen</option><option value="offen">unvollständig dokumentiert</option><option value="ok">vollständig dokumentiert</option></select>{/if}
  {#if anyFilter}<button type="button" class="link" onclick={() => { fDate = ""; fClient = ""; fKind = ""; fNote = ""; fInvoice = ""; fDoc = ""; }}>Filter löschen</button>{/if}
</div>
{#if !loading}<ListInfo total={rows.length} all={sessions.length} bind:page {size} noun={["Sitzung", "Sitzungen"]} />{/if}
{#if loading}<div class="card"><p class="muted busy">Wird geladen</p></div>
{:else}
  <SessionTable rows={pageRows} {clients} {kinds} {invoices} {fields} bind:sort onchange={loadAll} empty={anyFilter ? "Keine Sitzungen zu diesen Filtern." : "Keine Sitzungen."} />
{/if}
{#if !loading}<ListInfo total={rows.length} bind:page {size} noun={["Sitzung", "Sitzungen"]} bottom />{/if}
<div class="actions pagebar">
  <a class="btn" href={href(`/sitzungen/neu${clientId ? `?klient=${clientId}` : ""}`)}><Icon name="plus" size={16} /> Neu</a>
</div>
