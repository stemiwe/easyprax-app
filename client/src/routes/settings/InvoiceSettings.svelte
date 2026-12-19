<script lang="ts">
  // Einstellungen → Rechnungen (also the gear on the Rechnungen list): bank details, invoice texts and font, mail
  // templates. Letterhead, logo and signature are on every document, so they stay in Allgemein → Praxis.
  import Invoices from "./Invoices.svelte";
  import Templates from "./Templates.svelte";

  let { tab = "rechnungen" }: { tab?: string } = $props();
</script>

{#if tab === "vorlagen"}<Templates />{:else}<Invoices />{/if}
