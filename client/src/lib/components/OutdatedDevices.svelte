<script lang="ts">
  // After an update: which other devices still run an older version. The sync server refuses them until they update.
  // "Ausblenden" holds until the list changes (a lost device can't be removed yet).
  import type { SyncStatus } from "../api";

  let { sync }: { sync: SyncStatus | null | undefined } = $props();

  const KEY = "easyprax.outdated";
  const read = () => { try { return localStorage.getItem(KEY) ?? ""; } catch { return ""; } };
  let hidden = $state(read());
  const names = $derived(sync?.outdated ?? []);
  const id = $derived(names.join("\n"));

  function hide(): void {
    hidden = id;
    try { localStorage.setItem(KEY, id); } catch { /* storage unavailable: it just shows again next time */ }
  }
</script>

{#if names.length && hidden !== id}
  <div class="msg warning" role="status">
    <strong>Bitte auch {names.length === 1 ? "dieses Gerät" : "diese Geräte"} aktualisieren: {names.map((n) => `„${n}“`).join(", ")}</strong>
    <ul>
      <li>Dort easyPrax öffnen und „Jetzt aktualisieren“ wählen.</li>
      <li>Bis dahin werden dort keine Daten synchronisiert.</li>
      <li>Änderungen von dort gehen nicht verloren: Sie kommen nach dem Update.</li>
    </ul>
    <button type="button" class="btn small secondary" onclick={hide}>Ausblenden</button>
  </div>
{/if}
