<script lang="ts">
  // A small pie (inline SVG) for the dashboard cards. The text alternative is `title`; colours are CSS variables,
  // so dark mode follows the theme. No slices with a value = an empty ring; one slice = a full disc.
  type Slice = { value: number; color: string };
  let { slices, title, size = 76 }: { slices: Slice[]; title: string; size?: number } = $props();
  const R = 44, C = 50;
  const total = $derived(slices.reduce((a, s) => a + Math.max(s.value, 0), 0));
  const arcs = $derived.by(() => {
    let a = -Math.PI / 2;
    return slices.filter((s) => s.value > 0).map((s) => {
      const sweep = (s.value / total) * Math.PI * 2;
      const [x1, y1, x2, y2] = [C + R * Math.cos(a), C + R * Math.sin(a), C + R * Math.cos(a + sweep), C + R * Math.sin(a + sweep)];
      a += sweep;
      return { color: s.color, full: sweep > Math.PI * 2 - 1e-6, d: `M${C} ${C} L${x1} ${y1} A${R} ${R} 0 ${sweep > Math.PI ? 1 : 0} 1 ${x2} ${y2} Z` };
    });
  });
</script>

<svg class="minipie" viewBox="0 0 100 100" width={size} height={size} role="img" aria-label={title}>
  {#if total === 0}<circle cx={C} cy={C} r={R} class="empty" />
  {:else}{#each arcs as a, n (n)}
    {#if a.full}<circle cx={C} cy={C} r={R} style:fill="var({a.color})" />
    {:else}<path d={a.d} style:fill="var({a.color})" />{/if}
  {/each}{/if}
</svg>

<style>
  .minipie { flex: none; }
  path, circle { stroke: var(--card); stroke-width: 2; }
  .empty { fill: var(--soft); }
</style>
