<script lang="ts">
  // A date field that types like text (dd.mm.yyyy) and has its own small calendar. Unlike the native date picker,
  // the calendar of an empty field opens at `openAt` (e.g. 1983 for birth dates) instead of today.
  import { untrack } from "svelte";
  import { formatDate, parseDate, today } from "../format";

  let { id, value = $bindable(""), openAt = "", max = "", min = "1900-01-01", invalid = $bindable(false) }: {
    id: string; value?: string; openAt?: string; max?: string; min?: string; invalid?: boolean;
  } = $props();

  const MONTHS = ["Jänner", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
  let text = $state(formatDate(value));
  let open = $state(false);
  let year = $state(0);
  let month = $state(0);
  let root: HTMLDivElement;

  // Follow outside changes of the value (e.g. a record loaded after mount).
  $effect(() => { const v = value; untrack(() => { if ((parseDate(text) ?? "") !== v) text = formatDate(v); }); });

  function typed(): void {
    const t = text.trim();
    if (!t) { value = ""; invalid = false; return; }
    const d = parseDate(t);
    invalid = !d;
    if (d) { value = d; text = formatDate(d); }
  }

  function toggle(): void {
    if (open) { open = false; return; }
    const start = value || openAt || today();
    year = Number(start.slice(0, 4)); month = Number(start.slice(5, 7)) - 1;
    open = true;
  }

  const iso = (y: number, m: number, d: number) => `${y}-${String(m + 1).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
  const lastYear = $derived(Number((max || today()).slice(0, 4)));
  const years = $derived(Array.from({ length: lastYear - Number(min.slice(0, 4)) + 1 }, (_, i) => lastYear - i));
  const days = $derived.by(() => {
    const first = (new Date(Date.UTC(year, month, 1)).getUTCDay() + 6) % 7; // Monday first
    const count = new Date(Date.UTC(year, month + 1, 0)).getUTCDate();
    return [...Array(first).fill(0), ...Array.from({ length: count }, (_, i) => i + 1)] as number[];
  });

  function shift(by: number): void {
    month += by;
    if (month < 0) { month = 11; year -= 1; }
    if (month > 11) { month = 0; year += 1; }
  }

  function pick(d: number): void {
    value = iso(year, month, d); text = formatDate(value); invalid = false; open = false;
    root.querySelector<HTMLInputElement>("input")?.focus();
  }

  function outside(ev: PointerEvent): void { if (open && !root.contains(ev.target as Node)) open = false; }
</script>

<svelte:window onpointerdown={outside} onkeydown={(e) => { if (e.key === "Escape" && open) { e.stopPropagation(); open = false; } }} />
<div class="dateinput" bind:this={root}>
  <div class="dateinput-row">
    <input {id} type="text" inputmode="numeric" placeholder="TT.MM.JJJJ" autocomplete="off" bind:value={text} onchange={typed} onblur={typed}>
    <button type="button" class="datebtn" aria-label="Kalender öffnen" aria-expanded={open} onclick={toggle}>
      <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><rect x="3" y="5" width="18" height="16" rx="2" fill="none" stroke="currentColor" stroke-width="2"/><path d="M3 10h18M8 3v4M16 3v4" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>
    </button>
  </div>
  {#if open}
    <div class="datepop" role="dialog" aria-label="Datum wählen">
      <div class="datepop-head">
        <button type="button" aria-label="Voriger Monat" onclick={() => shift(-1)}>‹</button>
        <select aria-label="Monat" bind:value={month}>{#each MONTHS as m, i (m)}<option value={i}>{m}</option>{/each}</select>
        <select aria-label="Jahr" bind:value={year}>{#each years as y (y)}<option value={y}>{y}</option>{/each}</select>
        <button type="button" aria-label="Nächster Monat" onclick={() => shift(1)}>›</button>
      </div>
      <div class="datepop-grid">
        {#each ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"] as w (w)}<span>{w}</span>{/each}
        {#each days as d, i (i)}
          {#if d}
            {@const v = iso(year, month, d)}
            <button type="button" class:sel={v === value} disabled={(!!max && v > max) || v < min} onclick={() => pick(d)}>{d}</button>
          {:else}<span></span>{/if}
        {/each}
      </div>
    </div>
  {/if}
</div>
