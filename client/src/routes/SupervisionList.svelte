<script lang="ts">
  // Optional module "Supervisionen" (0.3): the recorded supervisions, newest first, with the hours summed. Looks and
  // behaves like the session list (reflow table on phones, confirmation before deleting).
  import type { Supervision } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { formatDate } from "../lib/format";
  import { sumUnits } from "../lib/goals";
  import { href } from "../lib/router.svelte";
  import { app, errorText, list, remove, toast } from "../lib/state.svelte";
  import { formatUnits } from "../lib/units";
  import { currentYear, inYear, yearOptions } from "../lib/year";
  import Icon from "../lib/components/Icon.svelte";
  import ListHead from "../lib/components/ListHead.svelte";
  import ListInfo, { pageOf } from "../lib/components/ListInfo.svelte";

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let items = $state<Supervision[]>([]);
  // "pro Jahr" counts the calendar year, so the list starts there; during the training everything is shown.
  // svelte-ignore state_referenced_locally (the page is created anew for every route)
  let fYear = $state(app.practice?.supervision_period === "training" ? "" : currentYear());
  let fText = $state("");
  const years = $derived(yearOptions(items.map((s) => s.date)));

  async function loadAll(): Promise<void> {
    try {
      items = await list("supervision");
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  const low = (t: string) => t.toLocaleLowerCase("de");
  const rows = $derived.by(() => {
    const q = low(fText.trim());
    return items.filter((s) => inYear(s.date, fYear) && (!q || low(s.supervisor).includes(q) || low(s.client_name ?? "").includes(q)));
  });
  const total = $derived(sumUnits(rows.map((s) => s.hours)));
  let page = $state(1);
  $effect(() => { void rows; page = 1; });
  const size = $derived(app.practice?.page_size_sessions ?? 100);
  const pageRows = $derived(pageOf(rows, page, size));

  async function del(s: Supervision): Promise<void> {
    if (busy || !(await ask(`Supervision vom ${formatDate(s.date)} bei ${s.supervisor} wirklich löschen?`, "Löschen", true))) return;
    busy = s.id; error = "";
    try {
      await remove("supervision", s.id);
      toast("Die Supervision wurde gelöscht.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<ListHead title="Supervisionen" settings="/einstellungen/supervisionen" />
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="filters wide" role="search">
  <select bind:value={fYear} aria-label="Jahr" class="f-narrow"><option value="">alle Jahre</option>{#each years as y (y)}<option value={y}>{y}</option>{/each}</select>
  <input type="search" bind:value={fText} placeholder="Supervisor:in oder Klient:in …" aria-label="Supervisor:in oder Klient:in enthält" autocomplete="off">
  {#if fText || fYear !== (app.practice?.supervision_period === "training" ? "" : currentYear())}<button type="button" class="link" onclick={() => { fText = ""; fYear = ""; }}>Filter löschen</button>{/if}
</div>
{#if !loading}<ListInfo total={rows.length} all={items.length} bind:page {size} noun={["Supervision", "Supervisionen"]} />{/if}
{#if loading}<div class="card"><p class="muted busy">Wird geladen</p></div>
{:else}
  <div class="card scroll">
    <table class="reflow supervisions">
      <thead><tr><th class="num">Datum</th><th>Supervisor:in</th><th class="num">Stunden</th><th>Sitzung</th><th class="rowacts">Aktionen</th></tr></thead>
      <tbody>
        {#each pageRows as s (s.id)}
          <tr>
            <td class="num" data-label="Datum"><a href={href(`/supervisionen/${s.id}/bearbeiten`)} data-tip="Bearbeiten">{formatDate(s.date)}</a></td>
            <td data-label="Supervisor:in">{s.supervisor}</td>
            <td class="num" data-label="Stunden">{formatUnits(s.hours)}</td>
            <td data-label="Sitzung">{#if s.session_id}<a href={href(`/sitzungen/${s.session_id}`)}>{formatDate(s.session_date)} · {s.client_name ?? ""}</a>{:else}<span class="muted">–</span>{/if}</td>
            <td class="rowacts"><a class="act" href={href(`/supervisionen/${s.id}/bearbeiten`)} title="Bearbeiten" aria-label="Supervision vom {formatDate(s.date)} bearbeiten"><Icon name="edit" /></a><button type="button" class="act" class:busy={busy === s.id} disabled={!!busy} onclick={() => del(s)} title="Löschen" aria-label="Supervision vom {formatDate(s.date)} löschen"><Icon name="trash" /></button></td>
          </tr>
        {:else}<tr><td colspan="5" class="muted">{items.length ? "Keine Supervisionen zu diesen Filtern." : "Noch keine Supervisionen."}</td></tr>{/each}
      </tbody>
      {#if rows.length}<tfoot><tr><td colspan="5" class="num sum">Summe aus {rows.length}: <b>{formatUnits(total)}</b> Stunden</td></tr></tfoot>{/if}
    </table>
  </div>
{/if}
{#if !loading}<ListInfo total={rows.length} bind:page {size} noun={["Supervision", "Supervisionen"]} bottom />{/if}
<div class="actions pagebar">
  <a class="btn" href={href("/supervisionen/neu")}><Icon name="plus" size={16} /> Neu</a>
</div>
