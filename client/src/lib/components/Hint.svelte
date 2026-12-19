<script lang="ts">
  // Help text as a soft info box with a round "?" (Stefan 2026-12-08). Hidden when help texts are switched off
  // (Einstellungen → Oberfläche; the switch sets data-help="off" on <html>, see lib/theme.ts and app.css).
  // Use: <Hint>Text</Hint>; for explanations only, never for status lines or empty-list notes.
  import type { Snippet } from "svelte";

  let { children }: { children: Snippet } = $props();
</script>

<div class="hint" role="note"><div>{@render children()}</div></div>
