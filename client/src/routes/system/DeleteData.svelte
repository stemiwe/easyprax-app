<script lang="ts">
  // Einstellungen → Daten löschen (Stefan 2026-12-08): every client, session, draft invoice and the mail log in one
  // go, optionally the settings too. Gated twice: a first question, then a dialog with a tick box and the typed
  // words; only then the core is called (which checks the words again). Final invoices stay (core, wipe.rs).
  import { onMount } from "svelte";
  import { ask } from "../../lib/confirm.svelte";
  import Dialog from "../../lib/components/Dialog.svelte";
  import Hint from "../../lib/components/Hint.svelte";
  import { go } from "../../lib/router.svelte";
  import { core, errorText, list, loadPractice, term, toast } from "../../lib/state.svelte";

  const WORDS = "ALLES LÖSCHEN";
  let counts = $state<{
    clients: number; sessions: number; drafts: number; finals: number; keptClients: number; mails: number;
    supervisions: number; trainings: number; appointments: number; meetRooms: number;
    bookings: number; trips: number; reports: number; applications: number; waitlist: number; groups: number;
  } | null>(null);
  let withSettings = $state(false);
  let open = $state(false);
  let understood = $state(false);
  let typed = $state("");
  let busy = $state(false);
  let error = $state("");
  const ready = $derived(understood && typed.trim() === WORDS && !busy);

  async function refresh(): Promise<void> {
    try {
      const [clients, sessions, invoices, mails, supervisions, trainings, appointments, meetRooms, bookings, trips, reports, applications, waitlist, groups] = await Promise.all([
        list("client"), list("session"), list("invoice"), list("mail_log"), list("supervision"), list("training"), list("appointment"), list("meet_room"),
        list("booking"), list("trip"), list("report"), list("insurance_application"), list("waitlist_entry"), list("client_group"),
      ]);
      const finals = invoices.filter((i) => i.finalized_at);
      const keptClients = new Set(finals.filter((i) => !i.anonymized).map((i) => i.client_id)).size;
      counts = {
        clients: clients.length, sessions: sessions.length, drafts: invoices.length - finals.length, finals: finals.length, keptClients,
        mails: mails.length, supervisions: supervisions.length, trainings: trainings.length, appointments: appointments.length, meetRooms: meetRooms.length,
        bookings: bookings.length, trips: trips.length, reports: reports.length, applications: applications.length, waitlist: waitlist.length, groups: groups.length,
      };
    } catch (e) {
      error = errorText(e);
    }
  }
  onMount(() => { void refresh(); });

  async function start(): Promise<void> {
    error = "";
    const what = withSettings ? "alle Daten und alle Einstellungen" : "alle Daten";
    if (!(await ask(`Wirklich ${what} löschen? Das gilt für alle verbundenen Geräte und lässt sich nicht rückgängig machen.`, "Weiter", true))) return;
    understood = false; typed = ""; open = true;
  }

  async function run(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (!ready) return;
    busy = true; error = "";
    try {
      const r = await core("delete_all_data", { confirm: typed.trim(), settings: withSettings });
      open = false;
      if (r.settings) await loadPractice();
      const kept = r.kept_invoices ? ` ${r.kept_invoices} abgeschlossene Rechnung${r.kept_invoices === 1 ? "" : "en"} aufbewahrt.` : "";
      toast(term(`Gelöscht: ${r.clients} Klient:innen, ${r.sessions} Sitzungen, ${r.invoices} Rechnungsentwürfe${r.supervisions ? `, ${r.supervisions} Supervisionen` : ""}${r.trainings ? `, ${r.trainings} Ausbildungen` : ""}${r.settings ? ", Einstellungen zurückgesetzt" : ""}.${kept}`), "ok", 8000);
      go("/");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<Hint><ul>
  <li>Löscht in einem Schritt alle Daten der Praxis; abgeschlossene Rechnungen bleiben.</li>
  <li>Mit Häkchen werden auch Sitzungsfelder, Dienstleistungen, Sitzungsdauern, E-Mail-Vorlagen und Praxis-Einstellungen zurückgesetzt.</li>
  <li>Dazu gehören Briefkopf, Bankverbindung, Logo, Unterschrift und E-Mail-Versand; der Name der Praxis bleibt.</li>
  <li>Geräte, Passwort, Wiederherstellungsschlüssel und Synchronisierung bleiben immer unverändert.</li>
</ul></Hint>
{#if error && !open}<p class="msg error" role="alert">{error}</p>{/if}
<div class="card form">
  <fieldset><legend>Was gelöscht wird</legend>
  <p>Löscht in einem Schritt:</p>
  {#if counts}
    <table>
      <tbody>
        <tr><td>{term("Klient:innen")}</td><td class="num">{counts.clients - counts.keptClients}</td></tr>
        <tr><td>Sitzungen mit allen Protokollen und Dateien</td><td class="num">{counts.sessions}</td></tr>
        <tr><td>Termine im Kalender</td><td class="num">{counts.appointments}</td></tr>
        <tr><td>Weitere Videolinks</td><td class="num">{counts.meetRooms}</td></tr>
        <tr><td>Rechnungsentwürfe</td><td class="num">{counts.drafts}</td></tr>
        <tr><td>Buchungen (Einnahmen &amp; Ausgaben)</td><td class="num">{counts.bookings}</td></tr>
        <tr><td>Fahrten im Fahrtenbuch</td><td class="num">{counts.trips}</td></tr>
        <tr><td>Berichte &amp; Bestätigungen</td><td class="num">{counts.reports}</td></tr>
        <tr><td>Kassenanträge</td><td class="num">{counts.applications}</td></tr>
        <tr><td>Wartelisteneinträge</td><td class="num">{counts.waitlist}</td></tr>
        <tr><td>Paare, Familien &amp; Gruppen</td><td class="num">{counts.groups}</td></tr>
        <tr><td>Supervisionen</td><td class="num">{counts.supervisions}</td></tr>
        <tr><td>Ausbildungen mit allen Dateien</td><td class="num">{counts.trainings}</td></tr>
        <tr><td>Einträge im E-Mail-Protokoll</td><td class="num">{counts.mails}</td></tr>
      </tbody>
    </table>
  {:else}<p class="muted busy">Wird gezählt</p>{/if}
  <p class="msg warning" role="note">
    <strong>Abgeschlossene Rechnungen bleiben erhalten</strong>: Sie müssen 7 Jahre aufbewahrt werden (§ 132 BAO) und lassen sich in easyPrax nicht löschen.
    {#if counts?.finals}Es bleiben {counts.finals} abgeschlossene Rechnung{counts.finals === 1 ? "" : "en"} und {counts.keptClients === 1 ? `die zugehörige Person` : `die ${counts.keptClients} zugehörigen ${term("Klient:innen")}`}.{/if}
  </p>
  <p class="msg error" role="note">Das Löschen erreicht <strong>alle verbundenen Geräte</strong> und lässt sich <strong>nicht rückgängig machen</strong>.
    Wiederherstellen geht nur aus einer eigenen Sicherung oder einem eigenen Export.</p>
  </fieldset>
  <fieldset><legend>Einstellungen</legend>
  <div class="field check"><label><input type="checkbox" bind:checked={withSettings}> auch Einstellungen zurücksetzen</label></div>
  </fieldset>
  <div class="actions"><button type="button" class="btn danger" disabled={busy || !counts} onclick={start}>Daten löschen …</button></div>
</div>

<Dialog bind:open title="Endgültig löschen">
  <form onsubmit={run} novalidate>
    {#if error}<p class="msg error" role="alert">{error}</p>{/if}
    <p>{withSettings ? "Alle Daten und Einstellungen" : "Alle Daten"} werden auf allen verbundenen Geräten gelöscht. Abgeschlossene Rechnungen bleiben.</p>
    <div class="field check"><label><input type="checkbox" bind:checked={understood}> Ich habe verstanden, dass das Löschen endgültig ist und sich nicht rückgängig machen lässt.</label></div>
    <div class="field">
      <label for="wipe-words">Zur Bestätigung <strong>{WORDS}</strong> eingeben</label>
      <input id="wipe-words" type="text" autocomplete="off" spellcheck="false" bind:value={typed} disabled={busy}>
    </div>
    <div class="actions">
      <button class="btn danger" class:busy disabled={!ready}>Endgültig löschen</button>
      <button type="button" class="btn secondary" disabled={busy} onclick={() => (open = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>
