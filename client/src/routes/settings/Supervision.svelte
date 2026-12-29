<script lang="ts">
  // Einstellungen → Supervisionen (0.3 / 0.5.1): switch module on, needed hours and period (year, X years, custom range, training).
  import type { SupervisionPeriod } from "../../lib/goals";
  import { app, errorText, loadPractice, save, toast } from "../../lib/state.svelte";
  import { formatUnits, parseUnits } from "../../lib/units";
  import DateInput from "../../lib/components/DateInput.svelte";
  import Field from "../../lib/components/Field.svelte";

  const p = app.practice!;
  let active = $state(p.supervision_active);
  let needed = $state(formatUnits(p.supervision_hours));
  let period = $state<SupervisionPeriod>(p.supervision_period ?? "year");
  let years = $state<number | null>(p.supervision_years ?? 5);
  let from = $state(p.supervision_from ?? "");
  let until = $state(p.supervision_until ?? "");
  let fromInvalid = $state(false);
  let untilInvalid = $state(false);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    const h = parseUnits(needed);
    if (Number.isNaN(h) || (h !== null && h <= 0)) e.hours = "Bitte eine Zahl über 0 eingeben, z. B. 50 oder 37,5 (oder leer lassen).";
    if (period === "years" && (years === null || !Number.isInteger(years) || years < 1 || years > 20)) {
      e.years = "Bitte eine ganze Zahl von 1 bis 20 Jahren eingeben.";
    }
    if (fromInvalid) e.from = "Bitte ein Datum wie 01.01.2026 eingeben.";
    if (untilInvalid) e.until = "Bitte ein Datum wie 31.12.2026 eingeben.";
    if (period === "custom" && from && until && from > until) e.from = "Das Startdatum liegt nach dem Enddatum.";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("practice", {
        supervision_active: active,
        supervision_hours: h,
        supervision_period: period,
        supervision_years: period === "years" ? (years ?? 5) : p.supervision_years ?? null,
        supervision_from: period === "custom" || period === "years" ? (from || null) : null,
        supervision_until: period === "custom" ? (until || null) : null,
      });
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
    help={["„pro Jahr“ zählt das laufende Kalenderjahr.", "„X Jahre“ zählt mehrere Jahre (z. B. 5 Jahre, wahlweise ab einem Startdatum).", "„Eigener Zeitraum“ zählt zwischen zwei frei wählbaren Daten.", "„während der Ausbildung unter Supervision“ zählt alle erfassten Stunden."]}>
    <select id="sv-period" bind:value={period}>
      <option value="year">pro Jahr</option>
      <option value="years">X Jahre</option>
      <option value="custom">Eigener Zeitraum</option>
      <option value="training">während der Ausbildung unter Supervision</option>
    </select></Field>
  {#if period === "years"}
    <div class="inline-fields">
      <Field label="Anzahl Jahre" id="sv-years" error={errors.years} help="z. B. 5 Jahre (1 bis 20).">
        <input id="sv-years" class="num" type="number" min="1" max="20" step="1" inputmode="numeric" bind:value={years}></Field>
      <Field label="Zählen ab (optional)" id="sv-from" error={errors.from} help="Leer = die letzten X Kalenderjahre inkl. dem laufenden Jahr.">
        <DateInput id="sv-from" bind:value={from} bind:invalid={fromInvalid} /></Field>
    </div>
  {:else if period === "custom"}
    <div class="inline-fields">
      <Field label="Von" id="sv-from" error={errors.from} help="Leer = ab Beginn.">
        <DateInput id="sv-from" bind:value={from} bind:invalid={fromInvalid} /></Field>
      <Field label="Bis" id="sv-until" error={errors.until} help="Leer = ohne Enddatum.">
        <DateInput id="sv-until" bind:value={until} bind:invalid={untilInvalid} /></Field>
    </div>
  {/if}
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button></div>
</form>
