<script lang="ts">
  // "Frühere Fassungen" of a final invoice that was edited (Stefan 2026-12-17: no PDF is ever overwritten, § 131 BAO).
  import type { InvoiceVersion } from "../api";
  import { formatDateTime } from "../format";
  import { core, errorText, toast } from "../state.svelte";
  import Dialog from "./Dialog.svelte";
  import PdfViewer from "./PdfViewer.svelte";

  let { versions, number }: { versions: InvoiceVersion[]; number: number | null } = $props();

  const others = $derived(versions.map((v, n) => ({ ...v, n: n + 1 })).filter((v) => !v.current).reverse());
  let open = $state(false);
  let title = $state("");
  let pdf = $state("");
  let busy = $state("");

  async function show(v: InvoiceVersion & { n: number }): Promise<void> {
    if (busy) return;
    busy = v.id;
    try {
      pdf = (await core("blob_get", { id: v.id })).data;
      title = `Rechnung ${number}, Fassung ${v.n} vom ${formatDateTime(v.at)}`;
      open = true;
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      busy = "";
    }
  }
</script>

{#if others.length}
  <h3>Frühere Fassungen</h3>
  <ul class="versions">
    {#each others as v (v.id)}
      <li><button type="button" class="btn small secondary" class:busy={busy === v.id} disabled={!!busy} onclick={() => show(v)}>Ansehen</button>
        <span>Fassung {v.n} vom {formatDateTime(v.at)}
          {#if v.sent}<span class="tag warn">auch verschickt</span>{/if}
          {#if v.late}<br><span class="muted">Gilt nicht: Die Rechnung war auf einem anderen Gerät schon verschickt.</span>{/if}</span></li>
    {/each}
  </ul>
{/if}

<Dialog bind:open big {title}>
  {#if pdf}<PdfViewer data={pdf} />{/if}
  <div class="actions gap"><button type="button" class="btn secondary" onclick={() => (open = false)}>Schließen</button></div>
</Dialog>

<style>
  .versions { list-style: none; margin: 0; padding: 0; }
  .versions li { display: flex; gap: 10px; align-items: baseline; margin-top: 8px; }
</style>
