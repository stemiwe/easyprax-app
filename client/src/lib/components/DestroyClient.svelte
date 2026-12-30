<script lang="ts">
  // "Daten vernichten" in the client record, only once the retention period is over (the core checks it again). The
  // dialog says what goes, what stays and what easyPrax can't reach; the core wants the typed word too.
  import type { Appointment, Client, Invoice, Session } from "../api";
  import { formatDate } from "../format";
  import { go } from "../router.svelte";
  import { app, core, errorText, toast } from "../state.svelte";
  import Dialog from "./Dialog.svelte";

  let { client, sessions, invoices, appointments = [] }: { client: Client; sessions: Session[]; invoices: Invoice[]; appointments?: Appointment[] } = $props();

  const WORD = "VERNICHTEN";
  let open = $state(false);
  let typed = $state("");
  let busy = $state(false);
  let error = $state("");
  const finals = $derived(invoices.filter((i) => i.locked).length);
  const drafts = $derived(invoices.length - finals);
  const unpaid = $derived(invoices.filter((i) => i.is_open).length);
  const synced = $derived(!!app.sync && app.sync.state !== "off");
  const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

  function start(): void { typed = ""; error = ""; open = true; }

  async function run(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (typed.trim() !== WORD || busy) return;
    busy = true; error = "";
    try {
      const r = await core("client_destroy", { client_id: client.id, confirm: typed.trim() });
      let serverNote = "";
      if (synced) {
        try {
          await core("sync_compact", {});
          serverNote = " Sync-Server bereinigt.";
        } catch {
          serverNote = " Sync-Server später unter Einstellungen → Geräte bereinigen.";
        }
      }
      open = false;
      toast(`Vernichtet: alle Daten der Person und ${count(r.sessions, "Sitzung", "Sitzungen")}. ${count(r.invoices, "Rechnung", "Rechnungen")} anonymisiert.${serverNote}`, "ok", 8000);
      go("/klienten", true);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if client.retention_over}
  <div class="msg warning due" role="note">
    <span><strong>Aufbewahrungsfrist abgelaufen:</strong> {sessions.length ? "letzte Sitzung" : "letzte Rechnung"} am {formatDate(client.last_date ?? null)}, vor mindestens 10 Jahren. Die Dokumentation ist zu vernichten.</span>
    <button type="button" class="btn danger" onclick={start}>Daten vernichten …</button>
  </div>
{/if}

<Dialog bind:open big title="Daten vernichten: {client.full_name}">
  <form onsubmit={run} novalidate>
    <p class="msg error" role="note"><strong>Das lässt sich nicht rückgängig machen</strong> und gilt für alle verbundenen Geräte.</p>
    <h3>Wird vernichtet</h3>
    <ul>
      <li>alle Stammdaten und Dateien der Person</li>
      <li>{count(sessions.length, "Sitzung", "Sitzungen")} mit allen Protokollen und Dateien</li>
      <li>{appointments.length ? `${count(appointments.length, "Termin", "Termine")} im Kalender` : "Termine im Kalender"}</li>
      <li>alle Berichte, Status psychicus, Testergebnisse, Kassenanträge, Kontingente, Mahnungen und Ereignisse</li>
      {#if finals}<li>die PDFs der Rechnungen, auch frühere Fassungen</li>{/if}
      {#if drafts}<li>{count(drafts, "Rechnungsentwurf", "Rechnungsentwürfe")}</li>{/if}
      <li>die Einträge im E-Mail-Protokoll</li>
    </ul>
    {#if finals}
      <h3>Bleibt für die Buchhaltung, anonymisiert</h3>
      <ul>
        <li>{count(finals, "Rechnung", "Rechnungen")} mit Nummer, Datum, Dienstleistung, Einheiten, Betrag und Zahlung</li>
        {#if unpaid}<li><strong>{count(unpaid, "Rechnung ist", "Rechnungen sind")} noch offen:</strong> Danach ist nicht mehr zu sehen, wer sie bezahlen muss.</li>{/if}
      </ul>
    {/if}
    <h3>Erreicht easyPrax nicht</h3>
    <ul>
      <li>Verschickte E-Mails, gespeicherte oder gedruckte Dokumente, eigene Sicherungen und Papierunterlagen: bitte selbst vernichten.</li>
      {#if synced}
        <li>Sync-Server: easyPrax bereinigt alte verschlüsselte Pakete und gelöschte Dateien direkt danach am Server (falls offline, später über Einstellungen → Geräte → „Sync-Server bereinigen“).</li>
        <li>Andere Geräte: Sie vernichten die Daten bei ihrer nächsten Synchronisierung, mit einer Version vor 0.3 erst nach dem Update.</li>
      {/if}
    </ul>
    {#if error}<p class="msg error" role="alert">{error}</p>{/if}
    <div class="field">
      <label for="destroy-word">Zur Bestätigung <strong>{WORD}</strong> eingeben</label>
      <input id="destroy-word" type="text" autocomplete="off" spellcheck="false" bind:value={typed} disabled={busy}>
    </div>
    <div class="actions">
      <button class="btn danger" class:busy disabled={typed.trim() !== WORD || busy}>Endgültig vernichten</button>
      <button type="button" class="btn secondary" disabled={busy} onclick={() => (open = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<style>
  .due { display: flex; gap: 12px; align-items: center; justify-content: space-between; flex-wrap: wrap; }
  .due > span { flex: 1 1 320px; }
  .due .btn { flex: none; }
  h3 { margin: 14px 0 4px; }
  ul { margin: 0; padding-left: 1.3em; }
  .field { margin-top: 16px; }
</style>
