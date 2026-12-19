<script lang="ts">
  // "Neue Version verfügbar": a bar at the top that never blocks work. Installing needs a second click in the
  // dialog, which says that the vault is locked and the app restarts.
  import Dialog from "./Dialog.svelte";
  import { app } from "../state.svelte";
  import { installNow, updates } from "../update.svelte";
  import { noteBlocks, percent, progressText } from "../update";

  const info = $derived(updates.info);
  const busy = $derived(updates.status?.phase === "downloading" || updates.status?.phase === "installing");
  const pct = $derived(updates.status ? percent(updates.status) : null);

  function later() {
    updates.later = true;
    updates.dialog = false;
    updates.status = null;
  }
</script>

{#if info && !updates.later}
  <div class="updatebar" role="status">
    <span><strong>Neue {info.prerelease ? "Testversion" : "Version"} {info.version} verfügbar.</strong>
      {#if !info.installable}Diese Installation aktualisiert sich nicht selbst: bitte das neue Paket installieren.{/if}</span>
    <span class="acts">
      <button type="button" class="btn small" onclick={() => (updates.dialog = true)}>{info.installable ? "Jetzt aktualisieren" : "Was ist neu?"}</button>
      <button type="button" class="btn small secondary" onclick={later}>Später</button>
    </span>
  </div>
{/if}

{#if info}
  <Dialog bind:open={updates.dialog} title="Neue {info.prerelease ? 'Testversion' : 'Version'} {info.version}">
    {#if info.notes}
      <div class="note release-notes">
        {#each noteBlocks(info.notes) as b, i (i)}
          {#if b.kind === "ul"}<ul class="list">{#each b.items as it, j (j)}<li>{it}</li>{/each}</ul>{:else}<p>{b.text}</p>{/if}
        {/each}
      </div>
    {:else}<p class="muted">Keine Versionshinweise.</p>{/if}
    {#if updates.status}
      {#if updates.status.phase === "error"}
        <p class="msg error" role="alert">{progressText(updates.status)}</p>
      {:else}
        <progress max="100" value={pct ?? undefined} aria-label="Fortschritt"></progress>
        <p class="muted" aria-live="polite">{progressText(updates.status)}</p>
      {/if}
    {/if}
    {#if (app.sync?.devices ?? 1) > 1}
      <p class="msg warning">Bitte danach auch alle anderen Geräte aktualisieren: Geräte mit einer älteren Version werden eventuell nicht mehr synchronisiert, bis sie aktualisiert sind.</p>
    {/if}
    {#if info.installable && !busy}
      <p class="msg warning">Zum Aktualisieren wird easyPrax gesperrt und neu gestartet; danach wieder mit dem Passwort entsperren. Ungespeicherte Eingaben vorher speichern.</p>
    {/if}
    <div class="actions">
      {#if info.installable}
        <button type="button" class="btn" disabled={busy} onclick={installNow}>{updates.status?.phase === "error" ? "Noch einmal versuchen" : "Jetzt aktualisieren"}</button>
      {/if}
      <button type="button" class="btn secondary" disabled={busy} onclick={later}>Später</button>
    </div>
  </Dialog>
{/if}
