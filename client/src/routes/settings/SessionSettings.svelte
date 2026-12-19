<script lang="ts">
  // Einstellungen → Sitzungen (also the gear on the Sitzungen list): fields, kinds, durations, dictation.
  import Ordered from "./Ordered.svelte";
  import Durations from "./Durations.svelte";
  import DictationSettings from "./Dictation.svelte";

  let { tab = "felder" }: { tab?: string } = $props();
</script>

{#if tab === "arten"}<Ordered type="session_kind" />
{:else if tab === "dauer"}<Durations />
{:else if tab === "diktat"}<DictationSettings />
{:else}<Ordered type="session_field" />{/if}
