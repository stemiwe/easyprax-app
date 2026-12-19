<script lang="ts" module>
  /** The rows of one page (size 0 = all). */
  export function pageOf<T>(rows: T[], page: number, size: number): T[] {
    if (!size || size <= 0) return rows;
    return rows.slice((page - 1) * size, page * size);
  }
</script>

<script lang="ts">
  // Header line of every list (Stefan 2026-12-07): how many rows are shown, and pages when there are more than
  // the list's page size (set on the list's settings page; 0 = all on one page).
  // bottom: the second copy under the table: only the pages (Stefan 2026-12-08: pages on top and at the bottom, centred).
  let { total, all = -1, page = $bindable(1), size = 0, noun, bottom = false }: {
    total: number; all?: number; page?: number; size?: number; noun: [string, string]; bottom?: boolean;
  } = $props();

  const pages = $derived(size > 0 ? Math.max(1, Math.ceil(total / size)) : 1);
  $effect(() => { if (page > pages) page = pages; if (page < 1) page = 1; });
  const from = $derived(total ? (size > 0 ? (page - 1) * size + 1 : 1) : 0);
  const to = $derived(size > 0 ? Math.min(total, page * size) : total);
  const word = (n: number) => (n === 1 ? noun[0] : noun[1]);
</script>

{#if !bottom || pages > 1}
<div class="listinfo" class:bottom role={bottom ? undefined : "status"}>
  <span class="count">
    {#if !bottom}{#if pages > 1}{from}–{to} von {total} {word(total)}{:else}{total} {word(total)}{/if}{#if all >= 0 && all !== total}{" "}(gefiltert aus {all}){/if}{/if}
  </span>
  {#if pages > 1}
    <span class="pager" role="group" aria-label={bottom ? "Seiten (unten)" : "Seiten"}>
      <button type="button" class="btn small secondary" disabled={page <= 1} onclick={() => (page = 1)} aria-label="Erste Seite">«</button>
      <button type="button" class="btn small secondary" disabled={page <= 1} onclick={() => (page -= 1)} aria-label="Vorige Seite">‹</button>
      <span>Seite {page} von {pages}</span>
      <button type="button" class="btn small secondary" disabled={page >= pages} onclick={() => (page += 1)} aria-label="Nächste Seite">›</button>
      <button type="button" class="btn small secondary" disabled={page >= pages} onclick={() => (page = pages)} aria-label="Letzte Seite">»</button>
    </span>
  {/if}
</div>
{/if}
