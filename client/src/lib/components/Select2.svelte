<script lang="ts">
  // Multi-select tag picker ("Select2"-style) for session fields with predefined options.
  // Stores selected tags as a comma-separated string, keeping previously saved tags even if removed from `options`.
  let {
    id,
    options = [],
    value = $bindable(""),
    placeholder = "Auswählen oder suchen …",
  }: { id: string; options: string[]; value?: string; placeholder?: string } = $props();

  let query = $state("");
  let open = $state(false);
  let active = $state(0);
  let inputEl: HTMLInputElement | undefined = $state();
  let listEl: HTMLUListElement | undefined = $state();

  const selected = $derived.by(() => {
    const out: string[] = [];
    const seen = new Set<string>();
    for (const part of value.split(/[,\n]+/)) {
      const t = part.trim();
      if (t && !seen.has(t)) {
        seen.add(t);
        out.push(t);
      }
    }
    return out;
  });

  const filtered = $derived.by(() => {
    const q = query.trim().toLocaleLowerCase("de");
    const chosen = new Set(selected);
    return options.filter((opt) => !chosen.has(opt) && (!q || opt.toLocaleLowerCase("de").includes(q)));
  });

  $effect(() => {
    if (active >= filtered.length) active = filtered.length ? filtered.length - 1 : -1;
    else if (active < 0 && filtered.length) active = 0;
  });

  function setSelected(next: string[]): void {
    value = next.join(", ");
  }

  function add(opt: string): void {
    const t = opt.trim();
    if (t && !selected.includes(t)) setSelected([...selected, t]);
    query = "";
    active = 0;
    open = true;
    inputEl?.focus();
  }

  function removeTag(opt: string): void {
    setSelected(selected.filter((x) => x !== opt));
    inputEl?.focus();
  }

  function move(step: number): void {
    if (!filtered.length) return;
    open = true;
    active = active < 0 ? 0 : (active + step + filtered.length) % filtered.length;
    listEl?.children[active]?.scrollIntoView({ block: "nearest" });
  }

  function keydown(e: KeyboardEvent): void {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      move(1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      move(-1);
    } else if (e.key === "Enter") {
      if (open && filtered.length > 0) {
        e.preventDefault();
        add(filtered[active >= 0 && active < filtered.length ? active : 0]);
      }
    } else if (e.key === "Escape") {
      open = false;
      active = -1;
    } else if (e.key === "Backspace" && !query && selected.length) {
      setSelected(selected.slice(0, -1));
    }
  }
</script>

<div class="select2">
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="select2-box" onpointerdown={(e) => {
    if (e.target === e.currentTarget) {
      e.preventDefault();
      inputEl?.focus();
      open = true;
    }
  }}>
    {#each selected as tag (tag)}
      <span class="select2-chip">
        {tag}
        <button type="button" aria-label="{tag} entfernen" onpointerdown={(e) => e.preventDefault()} onclick={() => removeTag(tag)}>×</button>
      </span>
    {/each}
    <input
      bind:this={inputEl}
      {id}
      type="text"
      class="select2-input"
      value={query}
      placeholder={selected.length ? "" : placeholder}
      autocomplete="off"
      role="combobox"
      aria-expanded={open}
      aria-controls="{id}-list"
      aria-autocomplete="list"
      onfocus={() => { open = true; active = filtered.length ? 0 : -1; }}
      oninput={(e) => { query = e.currentTarget.value; open = true; active = 0; }}
      onkeydown={keydown}
      onblur={() => { open = false; }}
    />
  </div>
  {#if open}
    <ul class="select2-list" id="{id}-list" role="listbox" bind:this={listEl}>
      {#each filtered as opt, i (opt)}
        <li
          role="option"
          aria-selected={i === active}
          class:active={i === active}
          onpointerdown={(e) => { e.preventDefault(); add(opt); }}
          onpointerenter={() => { active = i; }}
        >{opt}</li>
      {:else}
        <li class="select2-empty" role="presentation">
          {#if !options.length}Keine Optionen hinterlegt
          {:else if query.trim()}Keine Treffer
          {:else}Alle Optionen ausgewählt{/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .select2 { position: relative; }
  .select2-box {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
    min-height: 40px;
    padding: 4px 6px;
    border: 2px solid color-mix(in srgb, var(--accent) 70%, var(--text));
    border-radius: 8px;
    background: var(--card);
    color: var(--text);
    cursor: text;
  }
  .select2-box:focus-within {
    outline: 3px solid var(--accent);
    outline-offset: 0;
  }
  .select2-chip {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    background: var(--head);
    border: 1px solid var(--line);
    border-radius: 4px;
    padding: 2px 4px 2px 8px;
    font-size: .9rem;
    color: var(--text);
  }
  .select2-chip button {
    background: none;
    border: 0;
    cursor: pointer;
    color: var(--muted);
    font: inherit;
    line-height: 1;
    padding: 0 4px;
  }
  .select2-chip button:hover { color: var(--text); }
  .select2-input.select2-input {
    border: 0;
    outline: none;
    box-shadow: none;
    background: transparent;
    color: var(--text);
    padding: 2px 4px;
    margin: 0;
    width: auto;
    min-width: 90px;
    min-height: 0;
    flex: 1 1 120px;
  }
  .select2-input.select2-input:focus-visible { outline: none; }
  .select2-list {
    position: absolute;
    z-index: 20;
    left: 0;
    right: 0;
    max-height: 240px;
    overflow-y: auto;
    background: var(--card);
    border: 1px solid var(--line);
    border-radius: 6px;
    margin: 2px 0 0;
    padding: 0;
    list-style: none;
    box-shadow: 0 4px 12px rgba(0, 0, 0, .15);
  }
  .select2-list li {
    padding: 6px 10px;
    cursor: pointer;
    color: var(--text);
  }
  .select2-list li.active, .select2-list li:hover {
    background: var(--soft);
  }
  .select2-list li.select2-empty {
    color: var(--muted);
    cursor: default;
    background: none;
  }
  @media (pointer: coarse), (max-width: 900px) {
    .select2-box { min-height: 44px; }
    .select2-chip button { min-width: 28px; min-height: 28px; }
    .select2-list li { padding: 10px; }
  }
</style>
