<script lang="ts">
  // Einstellungen -> Export & Sicherung: encrypted `.easyprax` backup (recovery key only) and GDPR ZIP export.
  import { onDestroy } from "svelte";
  import type { AutoBackupEntry, BackupStatus, Commands } from "../../lib/api";
  import { formatDate, formatDateTime, today } from "../../lib/format";
  import { href } from "../../lib/router.svelte";
  import { inTauri } from "../../lib/env";
  import { app, core, errorCode, errorText, loadPractice, save, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";
  import Hint from "../../lib/components/Hint.svelte";
  import PasswordInput from "../../lib/components/PasswordInput.svelte";

  const WARN_PRESETS = [0, 1, 7, 14, 30] as const;
  let status = $state<BackupStatus | null>(null);
  let autoBackups = $state<AutoBackupEntry[]>([]);
  let cloudAvailable = $state(false);
  let busy = $state("");
  let error = $state("");
  let info = $state("");
  let passphrase = $state("");
  const initialWarn = app.practice?.backup_warn_days ?? 7;
  let warnPreset = $state<string>(WARN_PRESETS.includes(initialWarn as (typeof WARN_PRESETS)[number]) ? String(initialWarn) : "custom");
  let warnCustom = $state<number>(initialWarn > 0 ? initialWarn : 7);

  async function loadStatus(): Promise<void> {
    try {
      const [st, lst] = await Promise.all([core("backup_status", {}), core("backup_list", {})]);
      status = st;
      autoBackups = lst.backups ?? [];
      cloudAvailable = !!lst.cloud_available;
      if (status.warn_days != null) {
        const d = status.warn_days;
        warnPreset = WARN_PRESETS.includes(d as (typeof WARN_PRESETS)[number]) ? String(d) : "custom";
        if (d > 0) warnCustom = d;
      }
    } catch (e) {
      error = errorText(e);
    }
  }
  void loadStatus();

  async function runAutoBackup(): Promise<void> {
    if (busy) return;
    busy = "auto"; error = ""; info = "";
    try {
      const res = await core("backup_auto_run", {});
      const kb = Math.max(1, Math.round(res.size / 1024));
      const where = res.cloud_uploaded ? "lokal und verschlüsselt in der Sync-Cloud" : "lokal";
      info = `Automatische Sicherung (${formatDate(res.date)}) erstellt: ${kb} KB, ${where} gespeichert.`;
      toast("Automatische Sicherung erstellt.");
      await loadStatus();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function downloadAutoBackup(entry: AutoBackupEntry): Promise<void> {
    if (busy) return;
    busy = `dl-${entry.date}`; error = ""; info = "";
    try {
      const filename = `easyPrax-Sicherung-${entry.date}.easyprax`;
      const args: Commands["backup_download"]["args"] & { path?: string } = { date: entry.date, filename };
      if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${filename}`;
      await core("backup_download", args);
      toast(`Sicherung vom ${formatDate(entry.date)} gespeichert.`);
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function saveWarnDays(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const days = warnPreset === "custom" ? Number(warnCustom) : Number(warnPreset);
    if (!Number.isInteger(days) || days < 0 || days > 365) {
      error = "Sicherungserinnerung: bitte ganze Tage zwischen 0 (aus) und 365 eingeben.";
      return;
    }
    busy = "warn"; error = "";
    try {
      await save("practice", { backup_warn_days: days });
      await loadPractice();
      await loadStatus();
      toast("Sicherungserinnerung gespeichert.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  onDestroy(() => { passphrase = ""; });

  async function createBackup(): Promise<void> {
    if (busy) return;
    busy = "backup"; error = ""; info = "";
    try {
      const filename = `easyPrax-Sicherung-${today()}.easyprax`;
      const args: Commands["backup_create"]["args"] & { path?: string } = { filename };
      if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${filename}`;
      const res = await core("backup_create", args);
      status = { last_backup: res.last_backup, due: false, warn_days: status?.warn_days ?? app.practice?.backup_warn_days ?? 7 };
      const kb = Math.max(1, Math.round(res.size / 1024));
      const warn = res.missing_blobs ? ` (${res.missing_blobs} Dateien waren offline nicht lokal vorhanden)` : "";
      info = `Sicherung gespeichert: ${res.records} Datensätze, ${res.blobs} Dateien (${kb} KB)${warn}.`;
      toast("Verschlüsselte Sicherung erstellt.");
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function exportZip(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy || !passphrase) return;
    busy = "export"; error = ""; info = "";
    let cancelled = false;
    try {
      const filename = `easyPrax-Export-${today()}.zip`;
      const args: Commands["export_data"]["args"] & { path?: string } = { passphrase, filename };
      if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${filename}`;
      const res = await core("export_data", args);
      const miss = res.missing.length ? ` (${res.missing.length} Dateien nicht lokal verfügbar)` : "";
      info = `Datenexport gespeichert (${res.files} Dateien im ZIP${miss}).`;
      toast("Datenexport gespeichert.");
    } catch (e) {
      if (errorCode(e) === "cancelled") cancelled = true;
      else error = errorText(e);
    } finally {
      if (!cancelled) passphrase = "";
      busy = "";
    }
  }
</script>

<ul class="explain muted">
  <li>Verschlüsselte Sicherung (.easyprax): schützt die ganze Praxis – nur das Wiederherstellungsblatt kann sie öffnen.</li>
  <li>Datenexport (.zip): lesbare Stammdaten (Word, JSON, CSV) und Rechnungs-PDFs für Auskunft und Datenübertragbarkeit (DSGVO Art. 15 / 20).</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if info}<p class="msg" role="status">{info}</p>{/if}

<div class="card form">
  <fieldset>
    <legend>Automatische Sicherungen (Sync)</legend>
    {#if status?.sync_active}
      <Hint><ul>
        <li>Mit aktivierter Synchronisierung erstellt easyPrax beim ersten Start jedes Tages automatisch eine Ende-zu-Ende-verschlüsselte Sicherung (.easyprax) und lädt sie verschlüsselt in die Sync-Cloud.</li>
        <li>Aufbewahrung (automatische Bereinigung): <strong>{status.retention ?? "7 täglich · 4 wöchentlich · 12 monatlich"}</strong> (höchstens 23 Stände, deckt ein ganzes Jahr ab).</li>
        <li>Nur Ihr gedrucktes Wiederherstellungsblatt kann diese Sicherungen öffnen.</li>
      </ul></Hint>
      <p>Letzte automatische Sicherung: <strong>{status.last_auto_backup ? formatDateTime(status.last_auto_backup) : "wird beim nächsten Abgleich erstellt"}</strong>
        {#if status.last_cloud_backup} <span class="tag ok">Cloud: {formatDate(status.last_cloud_backup)}</span>{/if}</p>
      {#if autoBackups.length}
        <div class="scroll">
          <table class="reflow">
            <thead><tr><th>Datum</th><th class="num">Größe</th><th>Speicherort</th><th class="rowacts">Aktion</th></tr></thead>
            <tbody>
              {#each autoBackups as b (b.date)}
                <tr>
                  <td data-label="Datum">{formatDate(b.date)}</td>
                  <td class="num" data-label="Größe">{Math.max(1, Math.round(b.size / 1024))} KB</td>
                  <td data-label="Speicherort">
                    {#if b.cloud}<span class="tag ok">Cloud</span>{/if}
                    {#if b.local}<span class="tag">Lokal</span>{/if}
                  </td>
                  <td class="rowacts" data-label="Aktion">
                    <button type="button" class="btn small secondary" class:busy={busy === `dl-${b.date}`} disabled={!!busy} onclick={() => downloadAutoBackup(b)}>Speichern unter …</button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {:else if !cloudAvailable}
        <p class="muted">Noch keine automatische Sicherung vorhanden.</p>
      {/if}
      <div class="actions">
        <button type="button" class="btn secondary" class:busy={busy === "auto"} disabled={!!busy} onclick={runAutoBackup}>Jetzt automatisch sichern</button>
      </div>
    {:else}
      <p class="muted">Tägliche automatische verschlüsselte Cloud-Sicherungen (7 täglich, 4 wöchentlich, 12 monatlich) sind im Sync-Paket enthalten.
        <a href={href("/einstellungen/geraete")}>Synchronisierung einrichten</a></p>
    {/if}
  </fieldset>
</div>

<div class="card form">
  <fieldset>
    <legend>Verschlüsselte Sicherung (.easyprax)</legend>
    <Hint><ul>
      <li>Enthält alle Klient:innen, Sitzungen, Rechnungen, Termine und hochgeladenen Dateien.</li>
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

<form class="card form" onsubmit={saveWarnDays} novalidate>
  <fieldset>
    <legend>Erinnerung für Sicherungen (ganze Praxis)</legend>
    <Hint><ul>
      <li>Legt fest, ab wie vielen Tagen ohne Sicherung eine Warnung am Dashboard erscheint (Standard: 1× pro Woche / 7 Tage).</li>
      <li>„Aus“ schaltet die Erinnerung am Dashboard ab.</li>
    </ul></Hint>
    <div class="inline-fields">
      <Field label="Erinnerung" id="bk-warn">
        <select id="bk-warn" bind:value={warnPreset} disabled={!!busy}>
          <option value="7">Wöchentlich (alle 7 Tage) – Standard</option>
          <option value="1">Täglich (1 Tag)</option>
          <option value="14">Alle 2 Wochen (14 Tage)</option>
          <option value="30">Monatlich (30 Tage)</option>
          <option value="0">Aus (keine Erinnerung)</option>
          <option value="custom">Eigener Abstand (Tage) …</option>
        </select>
      </Field>
      {#if warnPreset === "custom"}
        <Field label="Abstand (Tage)" id="bk-warn-days">
          <input id="bk-warn-days" type="number" class="num" min="1" max="365" step="1" inputmode="numeric" bind:value={warnCustom} disabled={!!busy}>
        </Field>
      {/if}
    </div>
  </fieldset>
  <div class="actions">
    <button class="btn secondary" class:busy={busy === "warn"} disabled={!!busy}>Speichern</button>
  </div>
</form>

<form class="card form" onsubmit={exportZip} novalidate>
  <fieldset>
    <legend>Datenexport der gesamten Praxis (ZIP)</legend>
    <Hint><ul>
      <li>Ordner je Person mit lesbaren Stammdaten (Word), Sitzungsnotizen, Rechnungs-PDFs und Dateien.</li>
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
