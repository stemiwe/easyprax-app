<script lang="ts">
  import { app, dismissToast } from "../state.svelte";
</script>

<div class="toasts" aria-live="polite">
  {#each app.toasts as t (t.id)}
    <div class={t.kind} role={t.kind === "error" ? "alert" : "status"}>
      <span>{t.text}</span>
      <button type="button" aria-label="Schließen" onclick={() => dismissToast(t.id)}>×</button>
    </div>
  {/each}
</div>
