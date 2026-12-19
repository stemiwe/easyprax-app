<script lang="ts">
  import type { Snippet } from "svelte";

  let { label, id = "", help = "", error = "", check = false, children }: {
    label: string; id?: string; help?: string | string[]; error?: string; check?: boolean; children: Snippet;
  } = $props();
</script>

<div class="field" class:error={!!error} class:check>
  {#if check}
    <label>{@render children()} {label}</label>
  {:else}
    <label for={id}>{label}</label>
    {@render children()}
  {/if}
  {#if Array.isArray(help)}<small class="fhelp"><ul>{#each help as h (h)}<li>{h}</li>{/each}</ul></small>
  {:else if help}<small class="fhelp">{help}</small>{/if}
  {#if error}<ul class="errorlist"><li>{error}</li></ul>{/if}
</div>
