<script lang="ts">
  // Heading of a list page: title and, at the top right, the gear that opens the page's own settings.
  // Primary action buttons live in the sticky bottom `.actions.pagebar` (Stefan 2026-12-30).
  import { href } from "../router.svelte";
  import Icon from "./Icon.svelte";
  let { title, newHref = "", newLabel = "Neu", settings = "" }: { title: string; newHref?: string; newLabel?: string; settings?: string } = $props();
</script>

<div class="row listhead"><h1>{title}</h1>
  <span class="acts">
    {#if newHref}<a class="btn" href={newHref}><Icon name="plus" size={16} /> {newLabel.replace(/^\+\s*/, "")}</a>{/if}
    {#if settings}<a class="iconbtn" href={href(settings)} title="Einstellungen" aria-label="{title}: Einstellungen"><Icon name="gear" size={22} /></a>{/if}
  </span>
</div>
