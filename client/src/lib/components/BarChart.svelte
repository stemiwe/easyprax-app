<script lang="ts">
  // A plain bar chart of 12 months (inline SVG, no library). Values are numbers; `format` writes them for labels.
  let { values, labels, title, format = (v: number) => String(v), labelEvery = 1, width = 720 }: { values: number[]; labels: string[]; title: string; format?: (v: number) => string; labelEvery?: number; width?: number } = $props();
  const W = $derived(width), H = 220, PAD_L = 8, PAD_B = 26, PAD_T = 22;
  const max = $derived(Math.max(1, ...values));
  const step = $derived((W - PAD_L) / Math.max(1, values.length));
  const bar = $derived(step * 0.62);
  const y = (v: number) => H - PAD_B - (v / max) * (H - PAD_B - PAD_T);
</script>

<figure class="chart">
  <svg viewBox="0 0 {W} {H}" role="img" aria-label={title}>
    <line x1={PAD_L} x2={W} y1={H - PAD_B} y2={H - PAD_B} class="axis" />
    {#each values as v, i (i)}
      {@const x = PAD_L + i * step + (step - bar) / 2}
      {#if v > 0}<rect {x} y={y(v)} width={bar} height={H - PAD_B - y(v)} rx="3"><title>{labels[i]}: {format(v)}</title></rect>
        <text x={x + bar / 2} y={y(v) - 5} text-anchor="middle" class="val">{format(v)}</text>{/if}
      {#if (values.length - 1 - i) % labelEvery === 0}<text x={x + bar / 2} y={H - 8} text-anchor="middle" class="lab">{labels[i]}</text>{/if}
    {/each}
  </svg>
</figure>
