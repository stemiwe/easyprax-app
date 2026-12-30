<script lang="ts">
  // Optional module "Ausbildungen" (0.3): the recorded trainings, newest first, with the count and the ECTS summed.
  import type { Training } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { formatDate, truncate } from "../lib/format";
  import { sumUnits } from "../lib/goals";
  import { href } from "../lib/router.svelte";
  import { app, errorText, list, remove, toast } from "../lib/state.svelte";
  import { formatUnits } from "../lib/units";
  import { inYear, yearOptions } from "../lib/year";
  import Icon from "../lib/components/Icon.svelte";
  import ListHead from "../lib/components/ListHead.svelte";
  import ListInfo, { pageOf } from "../lib/components/ListInfo.svelte";

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let items = $state<Training[]>([]);
  let fYear = $state("");
  let fText = $state("");
  const years = $derived(yearOptions(items.map((t) => t.date)));

  async function loadAll(): Promise<void> {
    try {
      items = await list("training");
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
    return items.filter((t) => inYear(t.date, fYear) && (!q || low(t.title).includes(q) || low(t.remarks).includes(q)));
  });
  const ects = $derived(sumUnits(rows.map((t) => t.ects)));
  let page = $state(1);
  $effect(() => { void rows; page = 1; });
  const size = $derived(app.practice?.page_size_sessions ?? 100);
  const pageRows = $derived(pageOf(rows, page, size));

  async function del(t: Training): Promise<void> {
    if (busy || !(await ask(`Ausbildung „${t.title}“ vom ${formatDate(t.date)}${t.files.length ? " mit ihren Dateien" : ""} wirklich löschen?`, "Löschen", true))) return;
    busy = t.id; error = "";
    try {
      await remove("training", t.id);
      toast("Die Ausbildung wurde gelöscht.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<ListHead title="Ausbildungen" settings="/einstellungen/ausbildungen" />
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="filters wide" role="search">
  <select bind:value={fYear} aria-label="Jahr" class="f-narrow"><option value="">alle Jahre</option>{#each years as y (y)}<option value={y}>{y}</option>{/each}</select>
  <input type="search" bind:value={fText} placeholder="Titel oder Bemerkung …" aria-label="Titel oder Bemerkung enthält" autocomplete="off">
  {#if fText || fYear}<button type="button" class="link" onclick={() => { fText = ""; fYear = ""; }}>Filter löschen</button>{/if}
</div>
{#if !loading}<ListInfo total={rows.length} all={items.length} bind:page {size} noun={["Ausbildung", "Ausbildungen"]} />{/if}
{#if loading}<div class="card"><p class="muted busy">Wird geladen</p></div>
{:else}
  <div class="card scroll">
    <table class="reflow trainings">
      <thead><tr><th class="num">Datum</th><th>Titel</th><th class="num">ECTS</th><th>Bemerkungen</th><th class="num">Dateien</th><th class="rowacts">Aktionen</th></tr></thead>
      <tbody>
        {#each pageRows as t (t.id)}
          <tr>
            <td class="num" data-label="Datum">{formatDate(t.date)}</td>
            <td data-label="Titel"><a href={href(`/ausbildungen/${t.id}/bearbeiten`)} data-tip="Bearbeiten">{t.title}</a></td>
            <td class="num" data-label="ECTS">{formatUnits(t.ects) || "–"}</td>
            <td class="clip" data-label="Bemerkungen">{truncate(t.remarks.replace(/\s+/g, " "), 90)}</td>
            <td class="num" data-label="Dateien">{t.files.length || "–"}</td>
            <td class="rowacts"><a class="act" href={href(`/ausbildungen/${t.id}/bearbeiten`)} title="Bearbeiten" aria-label="Ausbildung {t.title} bearbeiten"><Icon name="edit" /></a><button type="button" class="act" class:busy={busy === t.id} disabled={!!busy} onclick={() => del(t)} title="Löschen" aria-label="Ausbildung {t.title} löschen"><Icon name="trash" /></button></td>
          </tr>
        {:else}<tr><td colspan="6" class="muted">{items.length ? "Keine Ausbildungen zu diesen Filtern." : "Noch keine Ausbildungen."}</td></tr>{/each}
      </tbody>
      {#if rows.length}<tfoot><tr><td colspan="6" class="num sum">Summe aus {rows.length}: <b>{(formatUnits(ects) || "0")}</b> ECTS</td></tr></tfoot>{/if}
    </table>
  </div>
{/if}
{#if !loading}<ListInfo total={rows.length} bind:page {size} noun={["Ausbildung", "Ausbildungen"]} bottom />{/if}
<div class="actions pagebar">
  <a class="btn" href={href("/ausbildungen/neu")}><Icon name="plus" size={16} /> Neu</a>
</div>
