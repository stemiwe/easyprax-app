<script lang="ts">
  // Einstellungen → Rechnungen (also the gear on the Rechnungen list): bank details, invoice texts and font,
  // payment reminders (Zahlungserinnerungen), and mail templates. Letterhead, logo and signature stay in Allgemein → Praxis.
  import Invoices from "./Invoices.svelte";
  import ReminderSettings from "./ReminderSettings.svelte";
  import Templates from "./Templates.svelte";

  let { tab = "rechnungen" }: { tab?: string } = $props();
</script>

{#if tab === "vorlagen"}<Templates />{:else if tab === "zahlungserinnerungen"}<ReminderSettings />{:else}<Invoices />{/if}
