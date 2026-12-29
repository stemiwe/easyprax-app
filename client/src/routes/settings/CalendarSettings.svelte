<script lang="ts">
  // Einstellungen → Kalender: optional module toggle (default OFF). Switching off hides, never deletes.
  import { app, errorText, loadPractice, save, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";

  const p = app.practice!;
  let active = $state(!!p.calendar_active);
  let busy = $state(false);
  let error = $state("");

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    busy = true; error = "";
    try {
      await save("practice", { calendar_active: active });
      await loadPractice();
      toast("Kalendereinstellungen gespeichert.");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<ul class="explain muted">
  <li>Kalender mit Wochen-, Tages-, Monats- und Listenansicht, Serienterminen, Terminerinnerungen per E-Mail, ICS-Export und Videolinks.</li>
  <li>Eingeschaltet erscheint „Kalender“ im Hauptmenü sowie heutige und offene Termine im Dashboard.</li>
  <li>Ausschalten blendet nur aus; bereits erfasste Termine bleiben gespeichert.</li>
</ul>
<form class="card form" onsubmit={submit} novalidate>
  <fieldset><legend>Kalender</legend>
    <Field label="Kalender verwenden" check>
      <input id="cal-active" type="checkbox" bind:checked={active}>
    </Field>
  </fieldset>
  <div class="actions"><button class="btn" class:busy disabled={busy}>Speichern</button></div>
</form>
