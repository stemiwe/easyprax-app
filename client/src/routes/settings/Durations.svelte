<script lang="ts">
  // Sitzungsdauer (Stefan 2026-12-07): the lengths a session can have (units, minutes, fee), and whether the session
  // list shows units or minutes.
  import type { SessionDuration } from "../../lib/api";
  import { ask } from "../../lib/confirm.svelte";
  import { formatMoney, parseMoney } from "../../lib/format";
  import { app, errorText, list, loadPractice, remove, save, term, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";
  import Icon from "../../lib/components/Icon.svelte";
  import { formatUnits, parseUnits } from "../../lib/units";

  // Units are typed as text ("1,5", "1,25": up to two decimals, Stefan 2026-12-08).
  interface Row { id: string; units: string; minutes: number | null; fee: string; was: string }

  const p = app.practice!;
  let measure = $state(p.session_measure ?? "units");
  let perUnit = $state<number | null>(p.minutes_per_unit);
  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let rows = $state<Row[]>([]);
  let fresh = $state<{ units: string; minutes: number | null; fee: string }>({ units: "", minutes: null, fee: "" });

  const asRow = (d: SessionDuration): Row => {
    const fee = d.fee ? formatMoney(d.fee) : "";
    const units = formatUnits(d.units);
    return { id: d.id, units, minutes: d.minutes, fee, was: JSON.stringify([units, d.minutes, fee, d.position]) };
  };

  async function loadAll(): Promise<void> {
    try {
      rows = (await list("session_duration")).map(asRow);
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  function unitsOf(text: string): number {
    const u = parseUnits(text);
    if (u === null || Number.isNaN(u) || u < 0.01 || u > 99.99) throw { code: "invalid", message: "Einheiten: bitte eine Zahl von 0,01 bis 99,99 eingeben, z. B. 1 oder 1,5 (höchstens zwei Nachkommastellen)." };
    return u;
  }

  function fields(r: { units: string; minutes: number | null; fee: string }, position: number): Partial<SessionDuration> {
    const units = unitsOf(r.units);
    if (!r.minutes || !Number.isInteger(r.minutes) || r.minutes < 1) throw { code: "invalid", message: "Minuten: bitte eine ganze Zahl über 0 eingeben." };
    const fee = r.fee.trim() ? parseMoney(r.fee) : null;
    if (r.fee.trim() && (fee === null || fee.startsWith("-"))) throw { code: "invalid", message: "Honorar: bitte einen Betrag eingeben, z. B. 90,00 (oder leer lassen)." };
    return { units, minutes: r.minutes, fee, position };
  }

  async function run(fn: () => Promise<void>, done: string): Promise<void> {
    if (busy) return;
    busy = true; error = "";
    try {
      await fn();
      toast(done);
    } catch (e) {
      error = errorText(e);
    }
    await loadAll();
    busy = false;
  }

  function move(i: number, step: number): void {
    const j = i + step;
    if (j < 0 || j >= rows.length) return;
    [rows[i], rows[j]] = [rows[j], rows[i]];
  }

  const saveAll = () => run(async () => {
    if (!perUnit || !Number.isInteger(perUnit) || perUnit < 1) throw { code: "invalid", message: "Minuten pro Einheit: bitte eine ganze Zahl ab 1 eingeben." };
    if (measure !== p.session_measure || perUnit !== p.minutes_per_unit) {
      await save("practice", { session_measure: measure, minutes_per_unit: perUnit });
      await loadPractice();
    }
    const units = rows.map((r) => unitsOf(r.units));
    const twice = units.find((u, i) => units.indexOf(u) !== i);
    if (twice) throw { code: "invalid", message: `Die Sitzungsdauer mit ${formatUnits(twice)} Einheit(en) ist zweimal da.` };
    // Units may be swapped between two rows: free the changed ones first (temporary high units), then write.
    const changed = rows.map((r, i) => [r, i] as const).filter(([r, i]) => JSON.stringify([r.units, r.minutes, r.fee, i + 1]) !== r.was);
    const all = changed.map(([r, i]) => [r, fields(r, i + 1)] as const);
    for (const [n, [r, f]] of all.entries()) if (parseUnits(JSON.parse(r.was)[0]) !== f.units) await save("session_duration", { units: (9999 - n) / 100 }, r.id);
    for (const [r, f] of all) await save("session_duration", f, r.id);
  }, "Gespeichert.");

  const add = () => run(async () => {
    await save("session_duration", fields(fresh, rows.length + 1));
    fresh = { units: "", minutes: null, fee: "" };
  }, "Sitzungsdauer angelegt.");

  async function del(r: Row): Promise<void> {
    if (await ask(`Sitzungsdauer „${r.units} Einheit(en), ${r.minutes} Minuten“ löschen? Sitzungen behalten ihre Einheiten und Minuten.`, "Löschen", true)) {
      await run(() => remove("session_duration", r.id).then(() => {}), "Gelöscht.");
    }
  }
</script>

<ul class="explain muted">
  <li>Die Dauer wählt man bei jeder Sitzung aus dieser Liste: Einheiten und Minuten werden übernommen.</li>
  <li>{term("Honorar: Betrag für diese Dauer auf neuen Rechnungen, wenn die Klient:in kein eigenes Honorar hat. Leer = Standardhonorar × Einheiten.")}</li>
  <li>{term("Das Standardhonorar steht unter Einstellungen → Rechnungen.")}</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else}
  <div class="card form scroll">
    <fieldset><legend>Anzeige</legend>
    <div class="inline-fields">
      <Field label="Spalte in der Sitzungsliste" id="d-measure" help="Was die Liste der Sitzungen pro Sitzung zeigt.">
        <select id="d-measure" bind:value={measure}><option value="units">Einheiten</option><option value="minutes">Minuten</option></select></Field>
      <Field label="Minuten pro Einheit" id="d-per" help="Für ältere Sitzungen, die nur Minuten haben, und für Einheiten ohne eigene Zeile hier.">
        <input id="d-per" type="number" min="1" step="1" inputmode="numeric" bind:value={perUnit}></Field>
    </div>
    </fieldset>
    <fieldset><legend>Sitzungsdauern</legend>
    {#if rows.length}
      <table class="fieldset">
        <thead><tr><th class="num">Einheiten</th><th class="num">Minuten</th><th class="num">Honorar (€)</th><th>Reihenfolge</th><th>Aktionen</th></tr></thead>
        <tbody>
          {#each rows as r, i (r.id)}
            <tr>
              <td><input type="text" class="num" inputmode="decimal" bind:value={r.units} autocomplete="off" aria-label="Einheiten"
                onblur={() => { const u = parseUnits(r.units); if (u !== null && !Number.isNaN(u)) r.units = formatUnits(u); }}></td>
              <td><input type="number" min="1" step="1" inputmode="numeric" bind:value={r.minutes} aria-label="Minuten"></td>
              <td><input type="text" inputmode="decimal" bind:value={r.fee} placeholder="Standard" autocomplete="off" aria-label="Honorar"
                onblur={() => { const m = parseMoney(r.fee); if (m) r.fee = formatMoney(m); }}></td>
              <td><span class="acts"><button type="button" class="btn small secondary" disabled={i === 0 || busy} aria-label="nach oben" onclick={() => move(i, -1)}>↑</button>
                <button type="button" class="btn small secondary" disabled={i === rows.length - 1 || busy} aria-label="nach unten" onclick={() => move(i, 1)}>↓</button></span></td>
              <td class="rowacts"><button type="button" class="act" disabled={busy} title="löschen" aria-label="Sitzungsdauer {r.units} Einheit(en) löschen" onclick={() => del(r)}><Icon name="trash" /></button></td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <p class="muted">Noch keine Sitzungsdauer angelegt: Bis dahin bietet jede Sitzung 1 bis 4 Einheiten zu je {perUnit ?? 50} Minuten an.</p>
    {/if}
    </fieldset>
    <div class="actions gap"><button type="button" class="btn" class:busy disabled={busy} onclick={saveAll}>Speichern</button></div>
  </div>
  <form class="card form" onsubmit={(e) => { e.preventDefault(); void add(); }}>
    <fieldset><legend>Neue Sitzungsdauer</legend>
    <div class="inline-fields">
      <div class="field"><label for="d-units">Einheiten</label><input id="d-units" type="text" class="num" inputmode="decimal" placeholder="z. B. 1,5" autocomplete="off" bind:value={fresh.units}></div>
      <div class="field"><label for="d-min">Minuten</label><input id="d-min" type="number" min="1" step="1" inputmode="numeric" bind:value={fresh.minutes}></div>
      <div class="field"><label for="d-fee">Honorar (€, leer = Standard)</label><input id="d-fee" type="text" inputmode="decimal" bind:value={fresh.fee} autocomplete="off"></div>
    </div>
    </fieldset>
    <div class="actions"><button class="btn secondary" disabled={busy || !fresh.units.trim() || !fresh.minutes}>Hinzufügen</button></div>
  </form>
{/if}
