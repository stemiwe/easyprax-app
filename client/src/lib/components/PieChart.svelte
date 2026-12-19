<script lang="ts">
  // A pie chart of a few slices (inline SVG, no library) with a legend that repeats the values as text.
  // Slice colours are CSS variables (`--accent`, `--brand`, ...) so the theme decides.
  type Slice = { label: string; value: number; color: string };
  let { slices, title }: { slices: Slice[]; title: string } = $props();
  const R = 88, C = 90;
  const total = $derived(slices.reduce((a, s) => a + s.value, 0));
  const arcs = $derived.by(() => {
    let a = -Math.PI / 2;
    return slices.filter((s) => s.value > 0).map((s) => {
      const sweep = (s.value / total) * Math.PI * 2;
      const [x1, y1, x2, y2] = [C + R * Math.cos(a), C + R * Math.sin(a), C + R * Math.cos(a + sweep), C + R * Math.sin(a + sweep)];
      a += sweep;
      return { ...s, full: sweep > Math.PI * 2 - 1e-6, d: `M${C} ${C} L${x1} ${y1} A${R} ${R} 0 ${sweep > Math.PI ? 1 : 0} 1 ${x2} ${y2} Z` };
    });
  });
  const pct = (v: number) => `${Math.round((v / total) * 100)} %`;
</script>

<figure class="pie">
  <svg viewBox="0 0 {2 * C} {2 * C}" role="img" aria-label={title}>
    {#if total === 0}<circle cx={C} cy={C} r={R} class="empty" />
    {:else}{#each arcs as a (a.label)}
      {#if a.full}<circle cx={C} cy={C} r={R} style:fill="var({a.color})"><title>{a.label}: {a.value}</title></circle>
      {:else}<path d={a.d} style:fill="var({a.color})"><title>{a.label}: {a.value} ({pct(a.value)})</title></path>{/if}
    {/each}{/if}
  </svg>
  <ul class="legend">
    {#each slices as s (s.label)}
      <li><span class="dot" style:background="var({s.color})"></span>{s.label}: <b>{s.value}</b>{#if total > 0} ({pct(s.value)}){/if}</li>
    {/each}
  </ul>
</figure>

<style>
  .pie { margin: 0; display: flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 12px 24px; }
  svg { width: min(100%, 320px); height: auto; flex: 1 1 220px; max-width: 320px; }
  path, circle { stroke: var(--card); stroke-width: 2; }
  .empty { fill: var(--soft); }
  .legend { list-style: none; margin: 0; padding: 0; }
  .legend li { display: flex; align-items: center; gap: 8px; }
  .legend b { font-variant-numeric: tabular-nums; }
  .dot { width: 14px; height: 14px; border-radius: 3px; flex: none; }
</style>
