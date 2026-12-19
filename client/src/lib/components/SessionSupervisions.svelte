<script lang="ts">
  // On a session's page (module "Supervisionen" switched on): the supervisions about this session and a link to add one.
  import type { Supervision } from "../api";
  import { formatDate } from "../format";
  import { href } from "../router.svelte";
  import { app, errorText, list } from "../state.svelte";
  import { formatUnits } from "../units";

  let { sessionId }: { sessionId: string } = $props();

  let items = $state<Supervision[]>([]);
  let loading = $state(true);
  let error = $state("");

  $effect(() => {
    if (!app.practice?.supervision_active) return;
    list("supervision").then((all) => (items = all.filter((s) => s.session_id === sessionId)), (e) => (error = errorText(e))).finally(() => (loading = false));
  });
</script>

{#if app.practice?.supervision_active}
  <h2>Supervisionen</h2>
  <div class="card">
    {#if error}<p class="msg error" role="alert">{error}</p>{/if}
    {#if loading}<p class="muted busy">Wird geladen</p>
    {:else if items.length}
      <ul class="plain">
        {#each items as s (s.id)}<li><a href={href(`/supervisionen/${s.id}/bearbeiten`)}>{formatDate(s.date)}</a> · {s.supervisor} · <span class="num">{formatUnits(s.hours)} Std.</span></li>{/each}
      </ul>
    {:else}<p class="muted">Noch keine Supervision zu dieser Sitzung.</p>{/if}
    <p><a class="btn small secondary" href={href(`/supervisionen/neu?sitzung=${sessionId}`)}>+ Supervision hinzufügen</a></p>
  </div>
{/if}
