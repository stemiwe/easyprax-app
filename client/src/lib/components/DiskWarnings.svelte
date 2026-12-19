<script lang="ts">
  // The disk-encryption warnings of this device: what is unencrypted and what to do about it.
  import type { DiskCheck } from "../api";
  let { check, onack, busy = false }: { check: DiskCheck; onack?: () => void; busy?: boolean } = $props();
</script>

<div class="msg warning" role="alert">
  <strong>Dieses Gerät ist nicht vollständig verschlüsselt.</strong>
  Die Daten der Praxis sind in der Anwendung verschlüsselt; ohne verschlüsselte Festplatte können aber Reste (z. B. aus dem Arbeitsspeicher) lesbar auf dem Gerät liegen.
  <ul class="list">
    {#each check.warnings as w (w.kind)}
      <li><strong>{w.title}</strong><br>{w.detail}</li>
    {/each}
  </ul>
  {#if onack && !check.acknowledged}
    <button type="button" class="btn small secondary" disabled={busy} onclick={onack}>Verstanden</button>
    <span class="muted">Der Hinweis kommt nach 30 Tagen wieder, solange das Gerät nicht verschlüsselt ist.</span>
  {/if}
</div>
