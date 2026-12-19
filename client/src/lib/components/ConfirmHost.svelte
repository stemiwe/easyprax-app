<script lang="ts">
  import { answer, confirmState } from "../confirm.svelte";

  let el: HTMLDialogElement | undefined = $state();
  $effect(() => {
    if (!el) return;
    if (confirmState.question && !el.open) el.showModal();
    else if (!confirmState.question && el.open) el.close();
  });
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); answer(false); }} aria-label="Bestätigen">
  {#if confirmState.question}
    {#if confirmState.question.text}<p>{confirmState.question.text}</p>{/if}
    {#if confirmState.question.points.length}
      <ul class="points">{#each confirmState.question.points as point, i (i)}<li>{point}</li>{/each}</ul>
    {/if}
    <div class="actions">
      <button type="button" class="btn" class:danger={confirmState.question.danger} onclick={() => answer(true)}>{confirmState.question.ok}</button>
      <button type="button" class="btn secondary" onclick={() => answer(false)}>Abbrechen</button>
    </div>
  {/if}
</dialog>

<style>
  .points { margin: 0 0 1em; padding-left: 1.3em; }
  .points li + li { margin-top: 4px; }
</style>
