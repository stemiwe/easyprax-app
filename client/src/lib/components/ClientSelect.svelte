<script lang="ts">
  // Client picker (Stefan 2026-12-14): type to filter by first name, last name or Kürzel; options show the Kürzel.
  // The value is the client id ("" = none), like the <select> it replaces. Same look as the ICD search (app.css).
  import { clientLabel, filterClients, type Pickable } from "../clientsearch";

  let { value = $bindable(""), clients, id, disabled = false, onchange }: {
    value?: string; clients: Pickable[]; id: string; disabled?: boolean; onchange?: () => void;
  } = $props();

  const chosen = $derived(clients.find((c) => c.id === value));
  let query = $state("");
  let typing = $state(false);
  let open = $state(false);
  let active = $state(-1);
  let listEl: HTMLUListElement | undefined = $state();

  const hits = $derived(open ? filterClients(clients, typing ? query : "") : []);
  const shown = $derived(typing ? query : chosen ? clientLabel(chosen) : "");

  function pick(c: Pickable): void {
    const changed = c.id !== value;
    value = c.id;
    typing = false; query = ""; open = false; active = -1;
    if (changed) onchange?.();
  }
  function typed(text: string): void {
    query = text; typing = true; open = true;
    active = text.trim() ? 0 : -1;
  }
  function move(step: number): void {
    if (!open) { open = true; return; }
    if (!hits.length) return;
    active = (active + step + hits.length) % hits.length;
    listEl?.children[active]?.scrollIntoView({ block: "nearest" });
  }
  function keydown(e: KeyboardEvent): void {
    if (e.key === "ArrowDown") { e.preventDefault(); move(1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); move(-1); }
    else if (e.key === "Enter" && open && active >= 0 && hits[active]) { e.preventDefault(); pick(hits[active]); }
    else if (e.key === "Escape" && open) { e.preventDefault(); open = false; typing = false; query = ""; }
  }
  function blur(): void {
    // Typed text that isn't a choice falls back to the chosen client; an emptied box clears the choice.
    if (typing && !query.trim() && value) { value = ""; onchange?.(); }
    open = false; typing = false; query = ""; active = -1;
  }
</script>

<div class="icd-box">
  <input {id} type="text" value={shown} {disabled} placeholder="Name oder Kürzel tippen …" autocomplete="off" spellcheck="false"
    role="combobox" aria-expanded={hits.length > 0} aria-controls="{id}-list" aria-autocomplete="list"
    oninput={(e) => typed(e.currentTarget.value)} onkeydown={keydown} onblur={blur}
    onfocus={(e) => { e.currentTarget.select(); open = true; }} onclick={() => (open = true)}>
  {#if hits.length}
    <ul class="icd-list client-list" id="{id}-list" role="listbox" bind:this={listEl}>
      {#each hits as c, i (c.id)}
        <!-- pointerdown, not click: the blur of the box would close the list first -->
        <li role="option" aria-selected={c.id === value} class:active={i === active} onpointerdown={(e) => { e.preventDefault(); pick(c); }}>
          {clientLabel(c)} <span class="muted">{c.kuerzel}{#if c.closed} · abgeschlossen{/if}</span></li>
      {/each}
    </ul>
  {:else if open && typing && query.trim()}
    <ul class="icd-list client-list" id="{id}-list" role="listbox"><li class="muted">Keine Treffer.</li></ul>
  {/if}
</div>
