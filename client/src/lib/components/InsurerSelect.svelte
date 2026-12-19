<script lang="ts">
  import { tick } from "svelte";
  import { CARRIERS, insurerLabel, isKnownInsurer, KFAS } from "../insurers";

  let { id, value = $bindable("") }: { id: string; value?: string } = $props();

  const OTHER = "__other";
  // "Andere" picked; a stored value that is not in the list (older entry, import) counts as "Andere" by itself.
  let other = $state(false);
  let text: HTMLInputElement | undefined = $state();
  const choice = $derived(isKnownInsurer(value) && !other ? value.trim() : other || value.trim() ? OTHER : "");

  async function pick(v: string): Promise<void> {
    if (v !== OTHER) { other = false; value = v; return; }
    if (!other && isKnownInsurer(value)) value = "";
    other = true;
    await tick();
    text?.focus();
  }
</script>

<select {id} value={choice} onchange={(e) => pick(e.currentTarget.value)}>
  <option value="">– keine Angabe –</option>
  <optgroup label="Sozialversicherung">{#each CARRIERS as i (i.value)}<option value={i.value}>{insurerLabel(i)}</option>{/each}</optgroup>
  <optgroup label="Krankenfürsorge (Länder und Gemeinden)">{#each KFAS as i (i.value)}<option value={i.value}>{insurerLabel(i)}</option>{/each}</optgroup>
  <option value={OTHER}>Andere …</option>
</select>
{#if choice === OTHER}
  <input id="{id}-other" class="insurer-other" type="text" bind:this={text} bind:value oninput={() => (other = true)} maxlength="100" autocomplete="off" aria-label="Andere Krankenkasse" placeholder="Name der Krankenkasse">
{/if}

<style>
  .insurer-other { margin-top: 6px; }
</style>
