<script lang="ts">
  // A passphrase field with show/hide. Never autocompleted, never spell-checked.
  let { value = $bindable(""), id, focus = false, disabled = false, placeholder = "" }: {
    value?: string; id: string; focus?: boolean; disabled?: boolean; placeholder?: string;
  } = $props();
  let show = $state(false);
  let el: HTMLInputElement | undefined = $state();
  $effect(() => { if (focus) el?.focus(); });
</script>

<div class="pw">
  <input bind:this={el} {id} type={show ? "text" : "password"} {value} {disabled} {placeholder} autocomplete="off" autocapitalize="off"
    spellcheck="false" oninput={(e) => (value = e.currentTarget.value)}>
  <button type="button" aria-pressed={show} onclick={() => (show = !show)}>{show ? "Verbergen" : "Anzeigen"}</button>
</div>
