<script lang="ts">
  // Guided tour: a box with a highlighted target, no library. Not modal: nothing behind it is blocked, and it
  // creates no data. Esc ends it. At phone width the box sits at the bottom of the screen.
  import { tick } from "svelte";
  import { go } from "../router.svelte";
  import { endTour, tour, tourSteps } from "../tour.svelte";

  const steps = $derived(tourSteps());
  const step = $derived(steps[Math.min(tour.step, steps.length - 1)]);
  const last = $derived(tour.step >= steps.length - 1);
  let rect = $state<{ top: number; left: number; width: number; height: number } | null>(null);
  let box = $state<HTMLElement>();
  let heading = $state<HTMLElement>();

  function measure(): void {
    for (const sel of step.target) {
      const el = document.querySelector<HTMLElement>(sel);
      const r = el?.getBoundingClientRect();
      if (r && r.width > 0 && r.height > 0) { rect = { top: r.top - 4, left: r.left - 4, width: r.width + 8, height: r.height + 8 }; return; }
    }
    rect = null;
  }

  // New step: show its page, then find the target (the page change and the menu need a moment).
  $effect(() => {
    const s = step;
    if (!tour.active) return;
    go(s.page);
    void tick().then(() => { measure(); heading?.focus(); });
    const later = setTimeout(measure, 250);
    return () => clearTimeout(later);
  });

  function key(e: KeyboardEvent): void {
    if (e.key === "Escape" && !document.querySelector("dialog:modal")) { e.preventDefault(); endTour(); }
  }

  const boxLeft = $derived(rect ? Math.max(12, Math.min(rect.left, (typeof innerWidth === "number" ? innerWidth : 1200) - 392)) : 0);
</script>

<svelte:window onkeydown={key} onresize={measure} />
{#if tour.active}
  {#if rect}<div class="tour-ring" aria-hidden="true" style="top:{rect.top}px;left:{rect.left}px;width:{rect.width}px;height:{rect.height}px"></div>
  {:else}<div class="tour-dim" aria-hidden="true"></div>{/if}
  <div class="tour-box" class:centered={!rect} role="dialog" aria-labelledby="tour-title" aria-describedby="tour-points" bind:this={box}
    style={rect ? `--tx:${boxLeft}px;--ty:${rect.top + rect.height + 14}px` : ""}>
    <p class="muted tour-count">Tour: Schritt {tour.step + 1} von {steps.length}</p>
    <h2 id="tour-title" tabindex="-1" bind:this={heading}>{step.title}</h2>
    <ul id="tour-points">{#each step.points as p (p)}<li>{p}</li>{/each}</ul>
    <div class="tour-actions">
      <button type="button" class="btn secondary" disabled={tour.step === 0} onclick={() => (tour.step -= 1)}>Zurück</button>
      {#if last}<button type="button" class="btn" onclick={endTour}>Fertig</button>
      {:else}<button type="button" class="btn" onclick={() => (tour.step += 1)}>Weiter</button>{/if}
      {#if !last}<button type="button" class="link" onclick={endTour}>Tour beenden</button>{/if}
    </div>
  </div>
{/if}

<style>
  .tour-ring { position: fixed; z-index: 90; border-radius: 10px; border: 3px solid #fff; outline: 3px solid var(--brand); box-shadow: 0 0 0 100vmax rgba(0, 0, 0, .5); pointer-events: none; }
  .tour-dim { position: fixed; inset: 0; z-index: 90; background: rgba(0, 0, 0, .5); pointer-events: none; }
  .tour-box { position: fixed; z-index: 91; left: var(--tx, 12px); top: var(--ty, 80px); width: min(380px, calc(100vw - 24px)); background: var(--card); color: var(--text); border: 2px solid var(--brand); border-radius: 12px; padding: 14px 16px; box-shadow: 0 10px 30px rgba(0, 0, 0, .35); }
  .tour-box.centered { left: 50%; top: 50%; transform: translate(-50%, -50%); }
  .tour-box h2 { margin: 0 0 6px; font-size: 1.15rem; outline: none; }
  .tour-box ul { margin: 0 0 12px; padding-left: 20px; }
  .tour-count { margin: 0 0 4px; font-size: .85rem; }
  .tour-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  @media (max-width: 900px) {
    .tour-box, .tour-box.centered { left: 12px; right: 12px; top: auto; bottom: 12px; width: auto; transform: none; max-height: 60vh; overflow-y: auto; }
  }
</style>
