<script lang="ts">
  // Einstellungen → Ausbildungen (0.3 / 0.5.1): switch module on, how many ECTS are needed until which date.
  import { app, errorText, loadPractice, save, toast } from "../../lib/state.svelte";
  import { formatUnits, parseUnits } from "../../lib/units";
  import DateInput from "../../lib/components/DateInput.svelte";
  import Field from "../../lib/components/Field.svelte";

  const p = app.practice!;
  let active = $state(p.training_active);
  let needed = $state(formatUnits(p.trainings_needed));
  let until = $state(p.trainings_until ?? "");
  let from = $state(p.trainings_from ?? "");
  let untilInvalid = $state(false);
  let fromInvalid = $state(false);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    const n = parseUnits(needed);
    if (Number.isNaN(n) || (n !== null && (n <= 0 || n > 10000))) e.needed = "Bitte eine Zahl über 0 eingeben, z. B. 30 oder 12,5 (oder leer lassen).";
    else if (n !== null && !until) e.until = "Bitte das Datum eingeben, bis wann die ECTS nötig sind.";
    if (from && until && from > until) e.from = "Das Datum liegt nach dem Fälligkeitsdatum.";
    if (untilInvalid) e.until = "Bitte ein Datum wie 31.12.2027 eingeben.";
    if (fromInvalid) e.from = "Bitte ein Datum wie 01.01.2026 eingeben.";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("practice", { training_active: active, trainings_needed: n, trainings_until: until || null, trainings_from: from || null });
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
  <li>Ausbildungen erfassen: Titel, Datum, ECTS, Bemerkungen und Dateien (z. B. Teilnahmebestätigung).</li>
  <li>Das Ziel zählt die gesammelten ECTS der erfassten Ausbildungen im gewählten Zeitraum.</li>
  <li>Eingeschaltet gibt es einen eigenen Punkt im Hauptmenü und eine Karte im Dashboard.</li>
  <li>Ausschalten blendet nur aus; Erfasstes bleibt gespeichert.</li>
</ul>
<form class="card form" onsubmit={submit} novalidate>
  <fieldset><legend>Ausbildungen</legend>
  <Field label="Ausbildungen verwenden" check>
    <input id="tr-active" type="checkbox" bind:checked={active}></Field>
  </fieldset>
  <fieldset><legend>Ziel (ECTS)</legend>
  <div class="inline-fields">
    <Field label="Benötigte ECTS" id="tr-needed" error={errors.needed} help="Summe der benötigten ECTS (Dezimal mit Komma möglich, z. B. 30 oder 12,5; leer = kein Zähler).">
      <input id="tr-needed" class="num" type="text" inputmode="decimal" bind:value={needed} autocomplete="off"></Field>
    <Field label="bis" id="tr-until" error={errors.until} help="Fälligkeitsdatum; danach zeigt das Dashboard, ob das Ziel erreicht wurde."><DateInput id="tr-until" bind:value={until} bind:invalid={untilInvalid} /></Field>
    <Field label="Zählen ab (optional)" id="tr-from" error={errors.from} help="Nur Ausbildungen ab diesem Datum zählen. Leer = alle."><DateInput id="tr-from" bind:value={from} bind:invalid={fromInvalid} /></Field>
  </div>
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button></div>
</form>
