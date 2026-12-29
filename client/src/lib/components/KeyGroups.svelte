<script lang="ts">
  // Input for a key in groups of 4 (recovery key: 14, pairing code: 8). Pasting a whole key into any box spreads
  // it over the boxes from there. With `check`, complete groups are checked by the core (`recovery_key_check`).
  import { untrack } from "svelte";
  import { call } from "../api";
  import { GROUP_LENGTH, groupLooksValid, joinGroups, normalizeGroup, normalizeKeyText, splitGroups } from "../recovery";

  let { groups = $bindable([]), count, check = false, status = $bindable("incomplete"), prefix = "key", disabled = false }: {
    groups?: string[]; count: number; check?: boolean; status?: "incomplete" | "bad" | "checksum" | "ok"; prefix?: string; disabled?: boolean;
  } = $props();

  let coreBad = $state<number | null>(null);
  let checksumBad = $state(false);
  let verifiedKey = $state("");
  let ticket = 0;
  const inputs: HTMLInputElement[] = [];

  $effect(() => { if (groups.length !== count) groups = Array.from({ length: count }, (_, i) => groups[i] ?? ""); });

  const complete = $derived(groups.length === count && groups.every((g) => g.length === GROUP_LENGTH));
  const localBad = $derived(groups.map((g) => g.length === GROUP_LENGTH && !groupLooksValid(g)));
  function isBad(i: number): boolean { return localBad[i] || coreBad === i; }

  $effect(() => {
    if (localBad.some(Boolean) || coreBad !== null) status = "bad";
    else if (!complete) status = "incomplete";
    else if (check && checksumBad) status = "checksum";
    else if (!check || verifiedKey === joinGroups(groups)) status = "ok";
    else status = "incomplete";
  });

  // Runs after typing and when the parent fills the groups.
  $effect(() => { void groups.join("-"); void untrack(verify); });

  async function verify(): Promise<void> {
    if (!check) return;
    const mine = ++ticket;
    // Only the complete groups from the start: an empty group in between would shift the rest.
    let n = 0;
    while (n < count && groups[n]?.length === GROUP_LENGTH) n++;
    if (n === 0) { coreBad = null; checksumBad = false; verifiedKey = ""; return; }
    const joined = joinGroups(groups.slice(0, n));
    try {
      const r = await call("recovery_key_check", { recovery_key: joined });
      if (mine !== ticket) return;
      coreBad = r.bad_group !== null && r.bad_group < n ? r.bad_group : null;
      checksumBad = n === count && !r.ok && coreBad === null;
      verifiedKey = n === count && r.ok ? joined : "";
    } catch {
      if (mine === ticket) { coreBad = null; checksumBad = false; verifiedKey = ""; }
    }
  }

  function typed(i: number, raw: string): void {
    const text = normalizeKeyText(raw);
    if (text.length > GROUP_LENGTH) {
      // A paste: spread over the boxes from here.
      const parts = splitGroups(text, count - i);
      parts.forEach((p, k) => (groups[i + k] = p));
      const last = Math.min(i + parts.length - 1, count - 1);
      const target = groups[last].length === GROUP_LENGTH && last < count - 1 ? last + 1 : last;
      inputs[target]?.focus();
    } else {
      groups[i] = normalizeGroup(raw);
      if (groups[i].length === GROUP_LENGTH && i < count - 1) inputs[i + 1]?.focus();
    }
    if (inputs[i] && inputs[i].value !== groups[i]) inputs[i].value = groups[i];
  }

  function key(i: number, e: KeyboardEvent): void {
    if (e.key === "Backspace" && !groups[i] && i > 0) { e.preventDefault(); inputs[i - 1]?.focus(); }
  }
</script>

<div class="keygroups" role="group" aria-label="Schlüssel in {count} Gruppen">
  {#each { length: count } as _, i (i)}
    <label>{i + 1}
      <input bind:this={inputs[i]} id="{prefix}-{i}" type="text" value={groups[i] ?? ""} {disabled} autocomplete="off" autocapitalize="characters"
        spellcheck="false" inputmode="text" aria-invalid={isBad(i)} class:bad={isBad(i)}
        class:good={check && (groups[i] ?? "").length === GROUP_LENGTH && !isBad(i) && !checksumBad}
        oninput={(e) => typed(i, e.currentTarget.value)} onkeydown={(e) => key(i, e)}>
    </label>
  {/each}
</div>
{#if status === "bad"}
  <p class="msg error" role="alert">Gruppe {(localBad.findIndex(Boolean) >= 0 ? localBad.findIndex(Boolean) : coreBad ?? 0) + 1} enthält ein Zeichen, das im Schlüssel nicht vorkommt. Bitte mit dem Blatt vergleichen.</p>
{:else if status === "checksum"}
  <p class="msg error" role="alert">Der Schlüssel stimmt noch nicht: Mindestens eine Gruppe ist vertippt. Bitte alle Gruppen mit dem Blatt vergleichen.</p>
{/if}
