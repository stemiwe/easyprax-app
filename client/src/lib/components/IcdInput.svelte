<script lang="ts">
  // ICD-10 field: chips for the chosen codes plus a search box that autocompletes from the catalogue.
  // The value stays the plain text "F32.1, F41.1" (port of the Django app's icd.js).
  import { loadIcd, searchIcd, type IcdEntry } from "../icd";

  let { value = $bindable(""), id }: { value?: string; id: string } = $props();

  let catalog = $state.raw<IcdEntry[]>([]);
  let query = $state("");
  let open = $state(false);
  let active = $state(-1);
  let search: HTMLInputElement | undefined = $state();
  let listEl: HTMLUListElement | undefined = $state();

  loadIcd().then((c) => (catalog = c)).catch(() => {});

  // Derived, so the list also appears when the catalogue arrives after the first key strokes.
  const hits = $derived(open ? searchIcd(catalog, query) : []);
  const codes = $derived(value.split(/[,;\s]+/).filter(Boolean));
  const titles = $derived.by(() => {
    const out: Record<string, string> = {};
    if (catalog.length) for (const [code, title] of catalog) if (codes.includes(code)) out[code] = title;
    return out;
  });

  function setCodes(next: string[]): void { value = next.join(", "); }
  function add(code: string): void {
    const c = code.trim().toUpperCase();
    if (c && !codes.includes(c)) setCodes([...codes, c]);
    query = ""; open = false; active = -1;
    search?.focus();
  }
  function typed(text: string): void {
    query = text;
    open = true;
    active = -1;
  }
  function move(step: number): void {
    if (!hits.length) return;
    active = (active + step + hits.length) % hits.length;
    listEl?.children[active]?.scrollIntoView({ block: "nearest" });
  }
  function keydown(e: KeyboardEvent): void {
    if (e.key === "ArrowDown") { e.preventDefault(); move(1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); move(-1); }
    else if (e.key === "Enter" || e.key === ",") {
      e.preventDefault();
      if (active >= 0) add(hits[active][0]);
      else if (/^[A-Za-z]\d\d(\.\w{1,2})?$/.test(query.trim())) add(query);
    } else if (e.key === "Escape") open = false;
    else if (e.key === "Backspace" && !query && codes.length) setCodes(codes.slice(0, -1));
  }
</script>

<div class="icd-box">
  <div class="icd-chips">
    {#each codes as code (code)}
      <span class="icd-chip" title={titles[code] ?? ""}>{code}{titles[code] ? ` ${titles[code]}` : ""}
        <button type="button" aria-label="{code} entfernen" onclick={() => setCodes(codes.filter((c) => c !== code))}>×</button></span>
    {/each}
  </div>
  <input bind:this={search} {id} type="text" value={query} placeholder="Code oder Begriff suchen, z. B. F32 oder Depression" autocomplete="off"
    spellcheck="false" role="combobox" aria-expanded={hits.length > 0} aria-controls="{id}-list" aria-autocomplete="list"
    oninput={(e) => typed(e.currentTarget.value)} onkeydown={keydown} onblur={() => (open = false)}>
  {#if hits.length}
    <ul class="icd-list" id="{id}-list" role="listbox" bind:this={listEl}>
      {#each hits as [code, title], i (code)}
        <!-- pointerdown, not click: the blur of the search box would close the list first -->
        <li role="option" aria-selected={i === active} class:active={i === active} onpointerdown={(e) => { e.preventDefault(); add(code); }}><b>{code}</b> {title}</li>
      {/each}
    </ul>
  {/if}
</div>
