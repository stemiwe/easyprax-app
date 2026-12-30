<script lang="ts">
  // "Zeitbestätigung erstellen" (Stefan 2026-12-08): asks for the start time (optional), lets the core make the PDF on
  // the letterhead with stamp/signature, stores it as a file of the session and shows it. Name, date, time or length
  // only: never diagnosis or treatment details.
  import type { Session } from "../api";
  import { formatDate } from "../format";
  import { core, errorText, toast } from "../state.svelte";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  import PdfViewer from "./PdfViewer.svelte";

  let { session, icon = false, onmade }: { session: Session; icon?: boolean; onmade?: (s: Session) => void } = $props();

  let open = $state(false);
  let start = $state("");
  let busy = $state(false);
  let error = $state("");
  let pdf = $state("");

  /** "10:50" from start + the session's minutes, or "". */
  const until = $derived.by(() => {
    const m = /^(\d{2}):(\d{2})$/.exec(start);
    if (!m || !session.minutes) return "";
    const end = (Number(m[1]) * 60 + Number(m[2]) + session.minutes) % (24 * 60);
    return `${String(Math.floor(end / 60)).padStart(2, "0")}:${String(end % 60).padStart(2, "0")}`;
  });

  function show(): void {
    start = ""; error = ""; pdf = ""; open = true;
  }

  async function make(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    busy = true; error = "";
    try {
      const made = await core("session_time_confirmation", { session_id: session.id, start });
      pdf = made.pdf;
      toast("Zeitbestätigung erstellt und bei den Dateien der Sitzung abgelegt.");
      onmade?.(made.session);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if icon}
  <button type="button" class="act" title="Zeitbestätigung erstellen" aria-label="Zeitbestätigung für die Sitzung vom {formatDate(session.date)} erstellen" onclick={show}><Icon name="clock" /></button>
{:else}
  <button type="button" class="btn secondary" onclick={show} title="Bestätigung über den Termin (Name, Datum, Uhrzeit) mit Briefkopf und Unterschrift, als PDF bei den Dateien der Sitzung"><Icon name="clock" size={16} /> Zeitbestätigung erstellen</button>
{/if}

<Dialog bind:open big={!!pdf} title="Zeitbestätigung · {formatDate(session.date)}">
  <div class="tc"><!-- also inside a table cell (row actions): no inherited alignment or nowrap -->
  {#if error}<p class="msg error" role="alert">{error}</p>{/if}
  {#if pdf}
    <PdfViewer data={pdf} />
    <p class="muted">Liegt jetzt bei den Dateien der Sitzung (zum Speichern oder Ausdrucken dort „Speichern unter …“).</p>
    <div class="actions gap"><button type="button" class="btn" onclick={() => (open = false)}>Schließen</button></div>
  {:else}
    <form onsubmit={make} novalidate>
      <p>Bestätigt Name, Datum und Uhrzeit des Termins, mit Briefkopf und Unterschrift (Einstellungen). Keine Diagnose, nichts über die Behandlung.</p>
      <div class="field"><label for="tc-start">Beginn (optional)</label>
        <input id="tc-start" type="time" bind:value={start} step="300">
        <small class="muted">{#if until}Bis {until} Uhr ({session.minutes} Minuten).{:else if start}Ohne Dauer: nur „um … Uhr“.{:else if session.minutes}Ohne Uhrzeit steht die Dauer ({session.minutes} Minuten) auf der Bestätigung.{:else}Ohne Uhrzeit steht nur das Datum auf der Bestätigung.{/if}</small></div>
      <div class="actions gap"><button class="btn" class:busy disabled={busy}>Erstellen</button>
        <button type="button" class="btn secondary" onclick={() => (open = false)}>Abbrechen</button></div>
    </form>
  {/if}
  </div>
</Dialog>

<style>
  .tc { text-align: left; white-space: normal; font-weight: normal; }
  .tc small { display: block; margin-top: 4px; }
  :global(td dialog) { text-align: left; white-space: normal; }
</style>
