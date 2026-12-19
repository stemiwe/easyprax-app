<script lang="ts">
  import type { Snippet } from "svelte";

  let { open = $bindable(false), title, big = false, children }: {
    open?: boolean; title: string; big?: boolean; children: Snippet;
  } = $props();
  let el: HTMLDialogElement | undefined = $state();

  $effect(() => {
    if (!el) return;
    if (open && !el.open) el.showModal();
    else if (!open && el.open) el.close();
  });
</script>

<dialog bind:this={el} class:big aria-label={title} onclose={() => (open = false)}>
  <h2>{title}</h2>
  {#if open}{@render children()}{/if}
</dialog>
