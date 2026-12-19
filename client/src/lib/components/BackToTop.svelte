<script lang="ts">
  // Floating "back to top" button, bottom left; only after the page has been scrolled down a bit.
  import { onMount } from "svelte";

  let shown = $state(false);
  onMount(() => {
    const check = () => { shown = window.scrollY > 400; };
    check();
    window.addEventListener("scroll", check, { passive: true });
    return () => window.removeEventListener("scroll", check);
  });
  const up = () => window.scrollTo({ top: 0, behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
</script>

{#if shown}<button type="button" class="totop noprint" title="Nach oben" aria-label="Nach oben" onclick={up}>↑</button>{/if}
