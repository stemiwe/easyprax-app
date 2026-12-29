<script lang="ts">
  // Floating status and error bar at the bottom of the window (Stefan 2026-12-29):
  // stays visible until dismissed, replaced by another message, or the user switches pages.
  // Automatically mirrors page-level `.msg.error` alerts (outside modal dialogs) and links settings mentions.
  import { onMount } from "svelte";
  import { linkifySettings } from "../errlinks";
  import { href } from "../router.svelte";
  import { app, clearDomErrorToast, dismissToast, toast } from "../state.svelte";

  onMount(() => {
    let lastDomText = "";
    const syncDomErrors = () => {
      const nodes = [...document.querySelectorAll<HTMLElement>("main .msg.error")].filter(
        (el) => !el.closest("dialog") && !el.closest(".toasts"),
      );
      const texts = nodes.map((el) => el.textContent?.trim() ?? "").filter(Boolean);
      const combined = texts[texts.length - 1] ?? "";
      if (combined && combined !== lastDomText) {
        lastDomText = combined;
        toast(combined, "error", undefined, true);
      } else if (!combined && lastDomText) {
        lastDomText = "";
        clearDomErrorToast();
      }
    };
    syncDomErrors();
    const obs = new MutationObserver(syncDomErrors);
    obs.observe(document.body, { childList: true, subtree: true, characterData: true });
    return () => obs.disconnect();
  });
</script>

<div class="toasts" aria-live="polite">
  {#each app.toasts as t (t.id)}
    <div class="{t.kind} {t.kind === 'error' ? 'msg error' : ''}" role={t.kind === "error" ? "alert" : "status"}>
      <span class="toast-text">
        {#each linkifySettings(t.text) as part, i (i)}
          {#if part.path}<a href={href(part.path)} onclick={() => dismissToast(t.id)}>{part.text}</a>{:else}{part.text}{/if}
        {/each}
      </span>
      <button type="button" aria-label="Schließen" onclick={() => dismissToast(t.id)}>×</button>
    </div>
  {/each}
</div>
