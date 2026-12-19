<script lang="ts">
  // "Zeilen pro Seite" of the three lists (Stefan 2026-12-07): from how many rows on a list shows pages; 0 = never.
  // Lives in Einstellungen → Oberfläche (since 0.3); the values are practice-wide, unlike the rest of that page.
  import type { Practice } from "../api";
  import { app, errorText, loadPractice, save, term, toast } from "../state.svelte";
  import Field from "./Field.svelte";

  type Key = "page_size_clients" | "page_size_sessions" | "page_size_invoices";
  const FIELDS: [Key, () => string][] = [["page_size_clients", () => term("Klient:innen")], ["page_size_sessions", () => "Sitzungen"], ["page_size_invoices", () => "Rechnungen"]];
  // svelte-ignore state_referenced_locally (the page is created anew for every route)
  let values = $state<Record<Key, number | null>>({
    page_size_clients: app.practice?.page_size_clients ?? 100, page_size_sessions: app.practice?.page_size_sessions ?? 100, page_size_invoices: app.practice?.page_size_invoices ?? 100,
  });
  let busy = $state(false);
  let error = $state("");

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    for (const [k] of FIELDS) {
      const v = values[k];
      if (v === null || !Number.isInteger(v) || v < 0 || v > 10000) { error = "Bitte ganze Zahlen von 0 bis 10000 eingeben."; return; }
    }
    busy = true; error = "";
    try {
      await save("practice", { ...values } as Partial<Practice>);
      await loadPractice();
      toast("Gespeichert.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<form class="card form" onsubmit={submit} novalidate>
  <fieldset><legend>Zeilen pro Seite (ganze Praxis)</legend>
    {#if error}<p class="msg error" role="alert">{error}</p>{/if}
    <ul class="explain muted">
      <li>Ab so vielen Zeilen teilt sich eine Liste auf Seiten auf; 0 = alle Zeilen auf einer Seite.</li>
    </ul>
    {#each FIELDS as [key, noun] (key)}
      <Field label={noun()} id="ps-{key}"><input id="ps-{key}" type="number" min="0" max="10000" step="1" inputmode="numeric" bind:value={values[key]} class="short"></Field>
    {/each}
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button></div>
</form>

<style>
  .short { max-width: 10em; }
</style>
