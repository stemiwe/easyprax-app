<script lang="ts">
  // Dashboard to-do (Stefan 2026-12-14): records whose last session is at least 10 years ago have to be destroyed.
  import type { Client } from "../api";
  import { formatDate } from "../format";
  import { href } from "../router.svelte";
  import { term } from "../state.svelte";

  let { clients }: { clients: Client[] } = $props();
  const due = $derived(clients.filter((c) => c.retention_over).sort((a, b) => ((a.last_date ?? "") < (b.last_date ?? "") ? -1 : 1)));
  const SHOW = 8;
  let all = $state(false);
</script>

{#if due.length}
  <div class="card todo">
    <h2>Aufbewahrungsfrist abgelaufen ({due.length})</h2>
    <p>{term("Die letzte Sitzung dieser Klient:innen ist mindestens 10 Jahre her: Die Dokumentation ist zu vernichten.")}</p>
    <ul class="plain">
      {#each all ? due : due.slice(0, SHOW) as c (c.id)}<li><a href={href(`/klienten/${c.id}`)}>{c.last_name} {c.first_name}</a> · zuletzt {formatDate(c.last_date ?? null)}</li>{/each}
    </ul>
    {#if !all && due.length > SHOW}<p><button type="button" class="link" onclick={() => (all = true)}>Alle {due.length} anzeigen</button></p>{/if}
  </div>
{/if}
