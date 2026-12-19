<script lang="ts">
  // Einstellungen → Supervisionen (0.3): switch the optional module on, how many hours are needed and over which period.
  import { app, errorText, loadPractice, save, toast } from "../../lib/state.svelte";
  import { formatUnits, parseUnits } from "../../lib/units";
  import Field from "../../lib/components/Field.svelte";

  const p = app.practice!;
  let active = $state(p.supervision_active);
  let needed = $state(formatUnits(p.supervision_hours));
  let period = $state<"year" | "training">(p.supervision_period ?? "year");
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    const h = parseUnits(needed);
    if (Number.isNaN(h) || (h !== null && h <= 0)) e.hours = "Bitte eine Zahl über 0 eingeben, z. B. 50 oder 37,5 (oder leer lassen).";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("practice", { supervision_active: active, supervision_hours: h, supervision_period: period });
      await loadPractice();
      toast("Einstellungen gespeichert.");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<ul class="explain muted">
  <li>Supervisionen erfassen: Supervisor:in, Datum, Stunden und auf Wunsch die Sitzung, um die es ging.</li>
  <li>Eingeschaltet gibt es einen eigenen Punkt im Hauptmenü und eine Karte im Dashboard.</li>
  <li>Ausschalten blendet nur aus; Erfasstes bleibt gespeichert.</li>
</ul>
<form class="card form" onsubmit={submit} novalidate>
  <fieldset><legend>Supervisionen</legend>
  <Field label="Supervisionen verwenden" check>
    <input id="sv-active" type="checkbox" bind:checked={active}></Field>
  </fieldset>
  <fieldset><legend>Ziel</legend>
  <Field label="Benötigte Stunden" id="sv-hours" error={errors.hours}
    help={["Leer = kein Zähler, nur die Summe der erfassten Stunden.", "Dezimal mit Komma möglich, z. B. 37,5."]}>
    <input id="sv-hours" class="num" type="text" inputmode="decimal" bind:value={needed} autocomplete="off"></Field>
  <Field label="Zeitraum" id="sv-period"
    help={["„pro Jahr“ zählt die Stunden des laufenden Kalenderjahres.", "„während der Ausbildung unter Supervision“ zählt alle erfassten Stunden."]}>
    <select id="sv-period" bind:value={period}><option value="year">pro Jahr</option><option value="training">während der Ausbildung unter Supervision</option></select></Field>
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button></div>
</form>
