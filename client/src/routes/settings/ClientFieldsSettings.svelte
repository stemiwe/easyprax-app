<script lang="ts">
  // Custom client fields (`client_field`): add, rename, toggle multiline, reorder, and delete.
  import type { ClientField } from "../../lib/api";
  import { ask } from "../../lib/confirm.svelte";
  import { errorText, list, remove, save, term, toast } from "../../lib/state.svelte";
  import Hint from "../../lib/components/Hint.svelte";
  import Icon from "../../lib/components/Icon.svelte";

  interface Row {
    id: string;
    label: string;
    multiline: boolean;
    was: string;
  }

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let rows = $state<Row[]>([]);
  let freshLabel = $state("");
  let freshMultiline = $state(false);

  const sig = (label: string, multiline: boolean, pos: number) => JSON.stringify([label.trim(), multiline, pos]);

  async function loadAll(): Promise<void> {
    loading = true;
    error = "";
    try {
      const items: ClientField[] = await list("client_field");
      rows = items.map((x) => ({
        id: x.id,
        label: x.label,
        multiline: x.multiline,
        was: sig(x.label, x.multiline, x.position),
      }));
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  function move(i: number, step: number): void {
    const j = i + step;
    if (j < 0 || j >= rows.length) return;
    [rows[i], rows[j]] = [rows[j], rows[i]];
  }

  async function run(fn: () => Promise<void>, done: string): Promise<void> {
    if (busy) return;
    busy = true;
    error = "";
    try {
      await fn();
      toast(done);
    } catch (e) {
      error = errorText(e);
    }
    await loadAll();
    busy = false;
  }

  const saveAll = () =>
    run(async () => {
      if (rows.some((r) => !r.label.trim())) {
        throw { code: "invalid", message: "Jedes Feld braucht eine Bezeichnung." };
      }
      for (let i = 0; i < rows.length; i++) {
        const r = rows[i];
        if (sig(r.label, r.multiline, i + 1) !== r.was) {
          await save("client_field", { label: r.label.trim(), multiline: r.multiline, position: i + 1 }, r.id);
        }
      }
    }, "Gespeichert.");

  const add = () =>
    run(async () => {
      await save("client_field", {
        label: freshLabel.trim(),
        multiline: freshMultiline,
        position: rows.length + 1,
      });
      freshLabel = "";
      freshMultiline = false;
    }, "Feld angelegt.");

  async function del(r: Row): Promise<void> {
    const ok = await ask(
      term(`Feld „${r.label}“ löschen? Bereits eingetragene Werte bleiben bei den Klient:innen gespeichert, werden aber nicht mehr angezeigt.`),
      "Löschen",
      true,
    );
    if (ok) await run(() => remove("client_field", r.id).then(() => {}), "Gelöscht.");
  }
</script>

<Hint>
  <ul>
    <li>Zusätzliche Felder für {term("Klient:innen")} (z. B. Notfallkontakt, Zuweiser:in, Medikamente).</li>
    <li>„Mehrzeilig“ zeigt ein großes Textfeld statt einer einzelnen Zeile.</li>
  </ul>
</Hint>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}

{#if loading}
  <p class="muted busy">Wird geladen</p>
{:else}
  <div class="card form scroll">
    <fieldset>
      <legend>{term("Eigene Klient:innen-Felder")}</legend>
      {#if rows.length}
        <table class="fieldset">
          <thead>
            <tr>
              <th>Bezeichnung</th>
              <th class="center">Mehrzeilig</th>
              <th>Reihenfolge</th>
              <th>Aktionen</th>
            </tr>
          </thead>
          <tbody>
            {#each rows as r, i (r.id)}
              <tr>
                <td><input type="text" bind:value={r.label} maxlength="100" autocomplete="off" aria-label="Bezeichnung"></td>
                <td class="center"><input type="checkbox" bind:checked={r.multiline} aria-label="{r.label}: mehrzeilig"></td>
                <td>
                  <span class="acts">
                    <button type="button" class="btn small secondary" disabled={i === 0 || busy} aria-label="nach oben" title="Nach oben" onclick={() => move(i, -1)}>↑</button>
                    <button type="button" class="btn small secondary" disabled={i === rows.length - 1 || busy} aria-label="nach unten" title="Nach unten" onclick={() => move(i, 1)}>↓</button>
                  </span>
                </td>
                <td class="rowacts">
                  <button type="button" class="act" disabled={busy} title="Löschen" aria-label="{r.label} löschen" onclick={() => del(r)}><Icon name="trash" /></button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <p class="empty">Noch keine eigenen Felder angelegt.</p>
      {/if}
    </fieldset>
    {#if rows.length}
      <div class="actions gap">
        <button type="button" class="btn" class:busy disabled={busy} onclick={saveAll}>Speichern</button>
      </div>
    {/if}
  </div>

  <form class="card form" onsubmit={(e) => { e.preventDefault(); void add(); }}>
    <fieldset>
      <legend>Neues Feld</legend>
      <div class="field">
        <label for="cf-new">Bezeichnung</label>
        <input id="cf-new" type="text" bind:value={freshLabel} maxlength="100" autocomplete="off" required placeholder="z. B. Notfallkontakt">
      </div>
      <div class="field check">
        <label><input type="checkbox" bind:checked={freshMultiline}> Mehrzeiliges Textfeld</label>
      </div>
    </fieldset>
    <div class="actions">
      <button class="btn secondary" disabled={busy || !freshLabel.trim()}>Hinzufügen</button>
    </div>
  </form>
{/if}

<style>
  th.center, td.center { text-align: center; width: 1%; }
</style>
