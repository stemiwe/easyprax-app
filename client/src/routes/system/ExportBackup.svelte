<script lang="ts">
  // Einstellungen -> Export & Sicherung: encrypted `.easyprax` backup (recovery key only) and GDPR ZIP export.
  import type { BackupStatus } from "../../lib/api";
  import { formatDateTime, today } from "../../lib/format";
  import { inTauri } from "../../lib/env";
  import { core, errorText, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";
  import Hint from "../../lib/components/Hint.svelte";
  import PasswordInput from "../../lib/components/PasswordInput.svelte";

  let status = $state<BackupStatus | null>(null);
  let busy = $state("");
  let error = $state("");
  let info = $state("");
  let passphrase = $state("");

  async function loadStatus(): Promise<void> {
    try {
      status = await core("backup_status", {});
    } catch (e) {
      error = errorText(e);
    }
  }
  void loadStatus();

  async function createBackup(): Promise<void> {
    if (busy) return;
    busy = "backup"; error = ""; info = "";
    try {
      const res = await core("backup_create", { filename: `easyPrax-Sicherung-${today()}.easyprax` });
      status = { last_backup: res.last_backup, due: false };
      const kb = Math.max(1, Math.round(res.size / 1024));
      const warn = res.missing_blobs ? ` (${res.missing_blobs} Dateien waren offline nicht lokal vorhanden)` : "";
      info = `Sicherung gespeichert: ${res.records} Datensätze, ${res.blobs} Dateien (${kb} KB)${warn}.`;
      toast("Verschlüsselte Sicherung erstellt.");
    } catch (e) {
      if ((e as { code?: string }).code !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function exportZip(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy || !passphrase) return;
    busy = "export"; error = ""; info = "";
    const typed = passphrase;
    passphrase = "";
    try {
      const res = await core("export_data", { passphrase: typed, filename: `easyPrax-Export-${today()}.zip` });
      const miss = res.missing.length ? ` (${res.missing.length} Dateien nicht lokal verfügbar)` : "";
      info = `Datenexport gespeichert (${res.files} Dateien im ZIP${miss}).`;
      toast("Datenexport gespeichert.");
    } catch (e) {
      if ((e as { code?: string }).code !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<ul class="explain muted">
  <li>Verschlüsselte Sicherung (.easyprax): schützt die ganze Praxis – nur das Wiederherstellungsblatt kann sie öffnen.</li>
  <li>Datenexport (.zip): lesbare Akten (Word, JSON, CSV) und Rechnungs-PDFs für Auskunft und Datenübertragbarkeit (DSGVO Art. 15 / 20).</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if info}<p class="msg" role="status">{info}</p>{/if}

<div class="card form">
  <fieldset>
    <legend>Verschlüsselte Sicherung (.easyprax)</legend>
    <Hint><ul>
      <li>Enthält alle Akten, Sitzungen, Rechnungen, Termine und hochgeladenen Dateien.</li>
      <li>Funktioniert auch ohne Sync-Server – ideal für die wöchentliche Sicherung auf einem USB-Stick.</li>
      <li>Zum Wiederherstellen genügt diese Datei zusammen mit dem gedruckten Wiederherstellungsblatt.</li>
    </ul></Hint>
    {#if status}
      <p>Letzte Sicherung: <strong>{status.last_backup ? formatDateTime(status.last_backup) : "noch keine"}</strong>
        {#if status.due} <span class="tag warn">Sicherung empfohlen</span>{/if}</p>
    {/if}
    {#if !inTauri}<p class="muted">In der Browser-Demo wird keine echte Datei geschrieben.</p>{/if}
    <div class="actions">
      <button type="button" class="btn" class:busy={busy === "backup"} disabled={!!busy} onclick={createBackup}>Sicherung erstellen …</button>
    </div>
  </fieldset>
</div>

<form class="card form" onsubmit={exportZip} novalidate>
  <fieldset>
    <legend>Datenexport der gesamten Praxis (ZIP)</legend>
    <Hint><ul>
      <li>Ordner je Person mit lesbarer Akte (akte.docx), Sitzungsnotizen, Rechnungs-PDFs und Dateien.</li>
      <li>Zusätzlich alle Tabellen als CSV (Excel/LibreOffice) und JSON; ohne Passwörter und Schlüssel.</li>
      <li>Achtung: Der ZIP-Export ist unverschlüsselt und enthält Gesundheitsdaten.</li>
    </ul></Hint>
    <Field label="Passwort dieses Geräts zur Bestätigung" id="exp-pass">
      <PasswordInput id="exp-pass" bind:value={passphrase} disabled={busy === "export"} />
    </Field>
  </fieldset>
  <div class="actions">
    <button class="btn secondary" class:busy={busy === "export"} disabled={!!busy || !passphrase}>Gesamte Praxis exportieren (ZIP) …</button>
  </div>
</form>
