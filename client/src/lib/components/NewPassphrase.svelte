<script lang="ts">
  // New passphrase, typed twice, with the core's strength meter. The parent owns the values and clears them.
  import { call } from "../api";
  import { MIN_PASSPHRASE } from "../env";
  import Field from "./Field.svelte";
  import PasswordInput from "./PasswordInput.svelte";

  let { value = $bindable(""), repeat = $bindable(""), ok = $bindable(false), prefix = "pp", label = "Passwort für dieses Gerät", disabled = false }: {
    value?: string; repeat?: string; ok?: boolean; prefix?: string; label?: string; disabled?: boolean;
  } = $props();

  let score = $state(0);
  let hint = $state("");
  let strong = $state(false);
  let ticket = 0;

  $effect(() => {
    const p = value;
    const mine = ++ticket;
    if (!p) { score = 0; hint = ""; strong = false; return; }
    const timer = setTimeout(async () => {
      try {
        const r = await call("passphrase_strength", { passphrase: p });
        if (mine === ticket) { score = r.score; hint = r.hint; strong = r.ok; }
      } catch { /* the meter just stays */ }
    }, 150);
    return () => clearTimeout(timer);
  });
  $effect(() => { ok = strong && [...value].length >= MIN_PASSPHRASE && value === repeat; });
</script>

<Field {label} id="{prefix}-1" help={[`Mindestens ${MIN_PASSPHRASE} Zeichen.`, "Am besten mehrere Wörter, die sonst niemand kennt.", "Entsperrt die Daten auf diesem Gerät; wird bei jedem Start gebraucht."]}>
  <PasswordInput id="{prefix}-1" bind:value {disabled} />
  <div class="meter" data-score={score} role="img" aria-label="Stärke {score} von 4"><i></i><i></i><i></i><i></i></div>
  {#if hint}<small aria-live="polite">{hint}</small>{/if}
</Field>
<Field label="Passwort wiederholen" id="{prefix}-2" error={repeat && value !== repeat ? "Die beiden Eingaben sind verschieden." : ""}>
  <PasswordInput id="{prefix}-2" bind:value={repeat} {disabled} />
</Field>
