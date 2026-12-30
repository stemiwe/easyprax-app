<script lang="ts">
  import type { Client, Invoice, Session } from "../lib/api";
  import { formatDate, formatMoney } from "../lib/format";
  import { href } from "../lib/router.svelte";
  import { sortRows, type SortState } from "../lib/sort";
  import { app, errorText, list, save, term, toast } from "../lib/state.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import ListInfo, { pageOf } from "../lib/components/ListInfo.svelte";
  import SortTh from "../lib/components/SortTh.svelte";
  import ListHead from "../lib/components/ListHead.svelte";
  import { formatUnits } from "../lib/units";

  interface Row { c: Client; n: number; open: number; last: string }

  let loading = $state(true);
  let error = $state("");
  let rows = $state<Row[]>([]);
  let q = $state("");
  let show = $state<"active" | "ended" | "all">("active");
  let sort = $state<SortState | null>({ key: "last_name", dir: "asc" });
  let fInsurer = $state("");
  let fFee = $state("");
  let page = $state(1);
  let busy = $state("");

  const COLUMNS: [string, string][] = [["kuerzel", "Kürzel"], ["last_name", "Nachname"], ["first_name", "Vorname"], ["fee", "Honorar"], ["sit", "Sitzungen"], ["units", "Einheiten"], ["treat", "Behandlungen"], ["medical", "Ärztliche Bestätigung"], ["last", "Letzte Sitzung"]];

  async function loadAll(): Promise<void> {
    try {
      const [clients, invoices, sessions] = await Promise.all([list("client"), list("invoice"), list("session")]);
      const byClient = (items: (Invoice | Session)[]) => {
        const m = new Map<string, (Invoice | Session)[]>();
        for (const x of items) m.set(x.client_id, [...(m.get(x.client_id) ?? []), x]);
        return m;
      };
      const inv = byClient(invoices), ses = byClient(sessions);
      rows = clients.map((c) => {
        const mine = (inv.get(c.id) ?? []) as Invoice[];
        const last = ((ses.get(c.id) ?? []) as Session[]).reduce((max, s) => (s.date > max ? s.date : max), "");
        return { c, n: mine.filter((i) => i.locked).length, open: mine.filter((i) => i.is_open).length, last };
      });
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  const insurers = $derived([...new Set(rows.map((r) => r.c.insurer).filter(Boolean))].sort((a, b) => a.localeCompare(b, "de")));
  const fees = $derived([...new Set(rows.map((r) => r.c.unit_fee ?? ""))].sort((a, b) => Number(a) - Number(b)));
  const anyFilter = $derived(!!(q || fInsurer || fFee || show !== "active"));

  const shown = $derived.by(() => {
    const needle = q.trim().toLowerCase();
    const filtered = rows.filter((r) =>
      (show === "all" || (show === "active") === !r.c.closed) &&
      (!fInsurer || (fInsurer === "-" ? !r.c.insurer : r.c.insurer === fInsurer)) &&
      (!fFee || (r.c.unit_fee ?? "") === fFee) &&
      (!needle || `${r.c.first_name} ${r.c.last_name} ${r.c.first_name}\n${r.c.kuerzel}\n${r.c.email}`.toLowerCase().includes(needle)));
    return sortRows(filtered, sort, (r, key) =>
      key === "fee" ? Number(r.c.unit_fee) : key === "n" ? r.n : key === "treat" ? r.c.session_count ?? 0 : key === "sit" ? r.c.sitting_count ?? 0 : key === "medical" ? (r.c.medical ? 1 : 0) : key === "units" ? r.c.unit_total ?? 0 : key === "last" ? r.last
        : key === "first_name" ? r.c.first_name : key === "email" ? r.c.email : key === "insurer" ? r.c.insurer : key === "kuerzel" ? r.c.kuerzel : r.c.last_name);
  });
  $effect(() => { void q; void show; void fInsurer; void fFee; page = 1; });
  const size = $derived(app.practice?.page_size_clients ?? 100);
  const pageRows = $derived(pageOf(shown, page, size));

  /** "Abgeschlossen" on or off, right from the list. */
  async function toggleClosed(r: Row): Promise<void> {
    if (busy) return;
    busy = r.c.id; error = "";
    try {
      const next = await save("client", { closed: !r.c.closed }, r.c.id);
      r.c = next;
      toast(next.closed ? `${next.full_name}: abgeschlossen.` : `${next.full_name}: wieder aktiv.`);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<ListHead title={term("Klient:innen")} settings="/einstellungen/praxis" />
<div class="tabs" role="navigation" aria-label={term("Bereiche Klient:innen")}>
  <a href={href("/klienten")} class="active" aria-current="page">{term("Klient:innen")}</a>
  <a href={href("/warteliste")}>Warteliste</a>
  <a href={href("/gruppen")}>Familien &amp; Paare</a>
</div>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="filters wide" role="search">
  <input type="search" bind:value={q} placeholder="Name, Kürzel oder E-Mail …" aria-label="Name, Kürzel oder E-Mail suchen" autocomplete="off">
  <select bind:value={show} aria-label="Anzeigen"><option value="active">aktive</option><option value="ended">abgeschlossene</option><option value="all">alle</option></select>
  <select bind:value={fInsurer} aria-label="Kasse"><option value="">alle Kassen</option>{#each insurers as k (k)}<option value={k}>{k}</option>{/each}<option value="-">ohne Kasse</option></select>
  <select bind:value={fFee} aria-label="Honorar"><option value="">alle Honorare</option>{#each fees as f (f)}<option value={f}>{formatMoney(f)} €</option>{/each}</select>
  {#if anyFilter}<button type="button" class="link" onclick={() => { q = ""; show = "active"; fInsurer = ""; fFee = ""; }}>Filter löschen</button>{/if}
</div>
<label class="sortbar">Sortieren nach
  <select value={sort?.key ?? "last_name"} onchange={(e) => (sort = { key: e.currentTarget.value, dir: e.currentTarget.value === "last" ? "desc" : "asc" })}>
    {#each COLUMNS as [key, label] (key)}<option value={key}>{label}</option>{/each}
  </select>
</label>
{#if !loading}<ListInfo total={shown.length} all={rows.length} bind:page {size} noun={[term("Klient:in"), term("Klient:innen")]} />{/if}
{#if !loading && !rows.length}
  <p class="import-link"><a href={href("/einstellungen/import")}>{term("Klient:innen")} importieren …</a></p>
{/if}
<div class="card scroll">
  {#if loading}<p class="muted busy">Wird geladen</p>
  {:else}
    <table class="reflow">
      <thead><tr>
        <SortTh bind:sort key="kuerzel" label="Kürzel" /><SortTh bind:sort key="last_name" label="Nachname" /><SortTh bind:sort key="first_name" label="Vorname" /><SortTh bind:sort key="email" label="E-Mail" />
        <SortTh bind:sort key="insurer" label="Kasse" /><SortTh bind:sort key="fee" label="Honorar" num /><SortTh bind:sort key="n" label="Rechnungen / offen" num />
        <SortTh bind:sort key="sit" label="Sitz." title="Sitzungen" num /><SortTh bind:sort key="units" label="Einh." title="Einheiten" num />
        <SortTh bind:sort key="treat" label="Beh." title="Behandlungen" num /><th class="check" data-tip="Ärztliche Bestätigung (hochgeladen oder gesehen)">Ärztl. B.</th><SortTh bind:sort key="last" label="Letzte Sitzung" num /><th class="rowacts">Aktionen</th>
      </tr></thead>
      <tbody>
        {#each pageRows as r (r.c.id)}
          <tr class:closed={r.c.closed}>
            <td class="fit"><a href={href(`/klienten/${r.c.id}`)} title={term("Klient:in öffnen")} aria-label="{term('Klient:in')} öffnen: {r.c.full_name}">{r.c.kuerzel}</a></td>
            <td data-label="Nachname">{r.c.last_name}{#if r.c.comment}{" "}<button type="button" class="noteicon" data-tip={r.c.comment} aria-label="Kommentar: {r.c.comment}"><Icon name="note" size={16} /></button>{/if}</td>
            <td data-label="Vorname">{r.c.first_name}</td>
            <td data-label="E-Mail">{r.c.email}</td><td data-label="Kasse">{r.c.insurer}</td>
            <td class="num" data-label="Honorar">{formatMoney(r.c.unit_fee)}</td>
            <td class="num" data-label="Rechnungen / offen">{r.n} / {r.open}</td>
            <td class="num" data-label="Sitzungen">{r.c.sitting_count ?? 0}</td>
            <td class="num" data-label="Einheiten">{formatUnits(r.c.unit_total ?? 0)}</td>
            <td class="num" data-label="Behandlungen">{r.c.session_count ?? 0}</td>
            <td class="check" data-label="Ärztliche Bestätigung">{#if r.c.medical}<span class="yes" role="img" aria-label="vorhanden" data-tip={r.c.medical_uploaded || r.c.medical_files?.length ? "Ärztliche Bestätigung hochgeladen" : "Ärztliche Bestätigung gesehen"}>✓</span>
              {:else}<span class="nope" role="img" aria-label="fehlt" data-tip="Keine ärztliche Bestätigung">✗</span>{/if}</td>
            <td class="num" data-label="Letzte Sitzung">{formatDate(r.last) || "–"}</td>
            <td class="rowacts">
              <a class="act" href={href(`/klienten/${r.c.id}`)} title={term("Klient:in öffnen")} aria-label="{term('Klient:in')} öffnen: {r.c.full_name}"><Icon name="search" /></a>
              <a class="act" href={href(`/sitzungen/neu?klient=${r.c.id}`)} title="Neue Sitzung" aria-label="Neue Sitzung: {r.c.full_name}"><span class="plus" aria-hidden="true">+</span><Icon name="sessions" /></a>
              <a class="act" href={href(`/rechnungen/neu?klient=${r.c.id}`)} title="Neue Rechnung" aria-label="Neue Rechnung: {r.c.full_name}"><span class="plus" aria-hidden="true">+</span><Icon name="money" /></a>
              <a class="act" href={href(`/klienten/${r.c.id}/bearbeiten`)} title="Bearbeiten" aria-label="Bearbeiten: {r.c.full_name}"><Icon name="edit" /></a>
              <button type="button" class="act" class:busy={busy === r.c.id} disabled={!!busy} onclick={() => toggleClosed(r)}
                title={r.c.closed ? "Ist abgeschlossen: wieder aktiv setzen" : "Als abgeschlossen markieren"}
                aria-label={r.c.closed ? `${r.c.full_name}: wieder aktiv setzen` : `${r.c.full_name}: als abgeschlossen markieren`} aria-pressed={r.c.closed}>
                <Icon name={r.c.closed ? "unarchive" : "archive"} /></button>
            </td>
          </tr>
        {:else}<tr><td colspan="13" class="muted">{anyFilter ? "Keine Einträge zu diesen Filtern." : "Keine Einträge."}</td></tr>{/each}
      </tbody>
    </table>
  {/if}
</div>
{#if !loading}<ListInfo total={shown.length} bind:page {size} noun={[term("Klient:in"), term("Klient:innen")]} bottom />{/if}
<div class="actions pagebar">
  <a class="btn" href={href("/klienten/neu")}><Icon name="plus" size={16} /> Neu</a>
</div>

<style>
  .check { text-align: center; }
  .yes { color: var(--ok); font-weight: 700; }
  .nope { color: var(--err); font-weight: 700; }
</style>
