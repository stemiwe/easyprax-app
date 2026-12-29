<script lang="ts">
  // First start: set up a new practice (with recovery sheet), join an existing one with a pairing code, or
  // restore with the recovery key.
  import { onDestroy } from "svelte";
  import logo from "../assets/logo.svg";
  import { call } from "../lib/api";
  import type { RecoveryInfo } from "../lib/api";
  import { DEFAULT_SERVER_URL, demo, inTauri } from "../lib/env";
  import { bytesToBase64 } from "../lib/format";
  import { MOCK_RECOVERY_KEY } from "../lib/mock";
  import { printPdf } from "../lib/pdf";
  import { PAIRING_GROUPS, RECOVERY_GROUPS, joinGroups, normalizeGroup, splitGroups } from "../lib/recovery";
  import { go } from "../lib/router.svelte";
  import { app, core, errorText, refreshState, setAppState, toast } from "../lib/state.svelte";
  import Dialog from "../lib/components/Dialog.svelte";
  import Field from "../lib/components/Field.svelte";
  import KeyGroups from "../lib/components/KeyGroups.svelte";
  import NewPassphrase from "../lib/components/NewPassphrase.svelte";
  import PdfViewer from "../lib/components/PdfViewer.svelte";
  import Hint from "../lib/components/Hint.svelte";
  import { armTour } from "../lib/tour.svelte";

  type Mode = "choose" | "setup" | "join" | "recover" | "backup";
  let mode = $state<Mode>("choose");
  let backupData = $state("");
  let backupName = $state("");
  let busy = $state(false);
  let error = $state("");

  // shared form values
  let practiceName = $state("");
  let deviceLabel = $state("");
  let serverUrl = $state(DEFAULT_SERVER_URL);
  // The access code waits in sessionStorage between "Weiter" and the confirmation, so a reload in between keeps it
  // (single use, it only lets one new practice onto the server; gone when the window closes).
  const CODE_KEY = "easyprax-setup-access-code";
  const storage = typeof sessionStorage !== "undefined" ? sessionStorage : null;
  let accessCode = $state(storage?.getItem(CODE_KEY) ?? "");
  let passphrase = $state("");
  let repeat = $state("");
  let passphraseOk = $state(false);

  // setup
  let step = $state<"form" | "sheet" | "confirm">("form");
  let info = $state<RecoveryInfo | null>(null);
  let noted = $state(false);
  let answers = $state<Record<number, string>>({});
  let sheetPdf = $state("");
  let sheetOpen = $state(false);

  // join
  let codeGroups = $state<string[]>([]);
  let codeStatus = $state<"incomplete" | "bad" | "checksum" | "ok">("incomplete");
  let checkNumber = $state("");
  let pollTimer: ReturnType<typeof setInterval> | null = null;

  // recover
  let keyGroups = $state<string[]>([]);
  let keyStatus = $state<"incomplete" | "bad" | "checksum" | "ok">("incomplete");

  const pending = $derived(app.state?.stage === "setup_pending");
  const startedPending = app.state?.stage === "setup_pending";
  let resuming = $state(startedPending);

  // A setup that was interrupted (app closed before the key was confirmed) continues at the recovery sheet.
  if (startedPending) {
    call("setup_info", {})
      .then((r) => { info = r; mode = "setup"; step = "sheet"; })
      .catch((e) => (error = errorText(e)))
      .finally(() => (resuming = false));
  }

  function clearSecrets(): void {
    passphrase = ""; repeat = ""; keyGroups = []; codeGroups = []; answers = {}; info = null; sheetPdf = ""; backupData = ""; backupName = "";
  }
  function stopPolling(): void {
    if (pollTimer) clearInterval(pollTimer);
    pollTimer = null;
  }
  onDestroy(() => { stopPolling(); clearSecrets(); });

  function choose(next: Mode): void {
    // Leaving the join screen drops a pairing that may still wait for the other device.
    if (mode === "join" && (pollTimer || checkNumber)) call("pairing_cancel", {}).catch(() => {});
    stopPolling(); clearSecrets();
    error = ""; step = "form"; noted = false; checkNumber = "";
    mode = next;
  }

  function finished(text: string): void {
    clearSecrets();
    go("/", true);
    toast(text);
  }

  // ---- new practice ----

  async function begin(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (busy || !passphraseOk) return;
    busy = true; error = "";
    const typed = passphrase;
    passphrase = ""; repeat = "";
    try {
      info = await call("setup_begin", { practice_name: practiceName.trim(), passphrase: typed, device_label: deviceLabel.trim() });
      if (accessCode.trim()) storage?.setItem(CODE_KEY, accessCode.trim()); else storage?.removeItem(CODE_KEY);
      step = "sheet";
      await refreshState();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function showSheet(): Promise<void> {
    busy = true; error = "";
    try {
      sheetPdf = (await call("setup_recovery_sheet", {})).pdf;
      sheetOpen = true;
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function confirmSetup(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (busy || !info) return;
    busy = true; error = "";
    try {
      const next = await call("setup_confirm", { answers: { ...answers } });
      armTour(); // a new practice only: the guided tour starts once on this device
      finished("Die Praxis ist eingerichtet. Das Wiederherstellungsblatt gut aufbewahren.");
      setAppState(next);
      connectDefault();
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  /** A new practice syncs through the default server right away (the server only gets ciphertext), with the access
   *  code if one was typed. Offline or refused: it stays local; Einstellungen → Geräte und Synchronisierung can try again. */
  function connectDefault(): void {
    if (!DEFAULT_SERVER_URL) return;
    const code = accessCode.trim();
    core("sync_configure", { server_url: DEFAULT_SERVER_URL, access_code: code })
      .then((s) => (app.sync = s))
      .catch((e) => { if (code) toast(`Synchronisierung nicht eingeschaltet: ${errorText(e)} (Einstellungen → Geräte und Synchronisierung)`, "error"); })
      .finally(() => { accessCode = ""; storage?.removeItem(CODE_KEY); });
  }

  async function cancelSetup(): Promise<void> {
    busy = true; error = "";
    try {
      setAppState(await call("setup_cancel", {}));
      accessCode = ""; storage?.removeItem(CODE_KEY);
      choose("choose");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  // ---- join with a pairing code ----

  async function join(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (busy || !passphraseOk || codeStatus !== "ok") return;
    busy = true; error = "";
    const typed = passphrase;
    passphrase = ""; repeat = "";
    try {
      const state = await call("pairing_join", { server_url: serverUrl.trim(), code: joinGroups(codeGroups), passphrase: typed, device_label: deviceLabel.trim() });
      codeGroups = [];
      checkNumber = state.check_number;
      if (state.state === "done") return joined();
      if (state.state === "expired") { error = "Der Kopplungscode ist abgelaufen. Bitte am anderen Gerät einen neuen erzeugen."; return; }
      pollTimer = setInterval(pollJoin, 2000);
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function pollJoin(): Promise<void> {
    try {
      const state = await call("pairing_state", {});
      if (state.check_number) checkNumber = state.check_number;
      if (state.state === "done") await joined();
      else if (state.state === "expired") {
        stopPolling(); checkNumber = "";
        error = "Die Kopplung wurde am anderen Gerät abgelehnt oder ist abgelaufen. Bitte dort einen neuen Code erzeugen.";
      }
    } catch (err) {
      stopPolling(); checkNumber = "";
      error = errorText(err);
    }
  }

  async function joined(): Promise<void> {
    stopPolling();
    finished("Dieses Gerät gehört jetzt zur Praxis. Die Daten werden synchronisiert.");
    await refreshState();
  }

  // ---- recovery ----

  async function recover(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (busy || !passphraseOk || keyStatus !== "ok") return;
    busy = true; error = "";
    const typed = passphrase, key = joinGroups(keyGroups);
    passphrase = ""; repeat = "";
    try {
      const next = await call("recover", { server_url: serverUrl.trim(), recovery_key: key, passphrase: typed, device_label: deviceLabel.trim() });
      finished("Die Praxis ist auf diesem Gerät wiederhergestellt.");
      setAppState(next);
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  function demoKey(): void {
    keyGroups = splitGroups(MOCK_RECOVERY_KEY, RECOVERY_GROUPS);
  }

  async function pickBackupFile(e: Event): Promise<void> {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file) return;
    backupName = file.name;
    backupData = bytesToBase64(new Uint8Array(await file.arrayBuffer()));
  }

  async function restoreBackup(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (busy || !passphraseOk || keyStatus !== "ok") return;
    if (!inTauri && !backupData && !demo) { error = "Bitte eine .easyprax-Sicherungsdatei wählen."; return; }
    busy = true; error = "";
    const typed = passphrase, key = joinGroups(keyGroups), data = backupData;
    let cancelled = false;
    try {
      const next = await call("backup_restore", { ...(data ? { data } : {}), recovery_key: key, passphrase: typed, device_label: deviceLabel.trim() });
      finished("Die Praxis wurde aus der Sicherungsdatei wiederhergestellt.");
      setAppState(next);
    } catch (err) {
      if ((err as { code?: string }).code === "cancelled") cancelled = true;
      else error = errorText(err);
    } finally {
      if (!cancelled) { passphrase = ""; repeat = ""; }
      busy = false;
    }
  }
</script>

<main>
  {#if resuming}
    <p class="muted busy">easyPrax wird geladen</p>
  {:else if pending && !info}
    <div class="card login">
      <p class="brand-login"><img src={logo} alt="" width="56" height="56"><br>easyPrax</p>
      <h1>Einrichtung nicht abgeschlossen</h1>
      {#if error}<p class="msg error" role="alert">{error}</p>{/if}
      <p>Die Einrichtung wurde begonnen, aber der Wiederherstellungsschlüssel wurde noch nicht bestätigt, und er lässt sich gerade nicht noch einmal anzeigen.</p>
      <button type="button" class="btn block" class:busy disabled={busy} onclick={cancelSetup}>Einrichtung neu beginnen</button>
    </div>
  {:else if mode === "choose"}
    <div class="card login wide">
      <p class="brand-login"><img src={logo} alt="" width="56" height="56"><br>easyPrax</p>
      <h1>Willkommen</h1>
      <p>Die Daten der Praxis werden auf diesem Gerät verschlüsselt gespeichert. Die Schlüssel liegen nur auf den eigenen Geräten und auf dem gedruckten Wiederherstellungsblatt.</p>
      <div class="choices">
        <button type="button" onclick={() => choose("setup")}><strong>Neue Praxis einrichten</strong><span>Zum ersten Mal mit easyPrax arbeiten.</span></button>
        <button type="button" onclick={() => choose("join")}><strong>Gerät zu bestehender Praxis hinzufügen</strong><span>Mit dem Kopplungscode, den ein schon eingerichtetes Gerät anzeigt.</span></button>
        <button type="button" onclick={() => choose("recover")}><strong>Mit Wiederherstellungsschlüssel einrichten</strong><span>Wenn kein anderes Gerät mehr da ist: mit dem Wiederherstellungsblatt.</span></button>
        <button type="button" onclick={() => choose("backup")}><strong>Aus Sicherungsdatei wiederherstellen</strong><span>Ohne Server: mit einer .easyprax-Sicherung und dem Wiederherstellungsblatt.</span></button>
      </div>
      {#if demo}<p class="muted"><span class="demo">Demo</span> Diese Seite läuft im Browser ohne den Kern der Anwendung: Alles ist erfunden und nach dem Neuladen wieder weg.</p>{/if}
    </div>

  {:else if mode === "setup"}
    <div class="card login wide">
      <h1>Neue Praxis einrichten</h1>
      <ol class="steps" aria-label="Schritte">
        <li class:now={step === "form"}>1 Praxis und Passwort</li>
        <li class:now={step === "sheet"}>2 Wiederherstellungsblatt</li>
        <li class:now={step === "confirm"}>3 Bestätigen</li>
      </ol>
      {#if error}<p class="msg error" role="alert">{error}</p>{/if}

      {#if step === "form"}
        <form onsubmit={begin}>
          <Field label="Name der Praxis" id="su-name"><input id="su-name" type="text" bind:value={practiceName} required maxlength="200" autocomplete="off"></Field>
          <Field label="Name dieses Geräts" id="su-device" help={["z. B. „Laptop Praxis“.", "Erscheint so in der Geräteliste."]}><input id="su-device" type="text" bind:value={deviceLabel} required maxlength="100" autocomplete="off"></Field>
          <NewPassphrase bind:value={passphrase} bind:repeat bind:ok={passphraseOk} prefix="su-pp" disabled={busy} />
          <Field label="Zugangscode" id="su-code" help={["Den Code erhalten Sie von easyPrax.", "Ohne Code arbeitet die Praxis nur auf diesem Gerät.", "Später einschaltbar: Einstellungen → Geräte und Synchronisierung."]}>
            <input id="su-code" type="text" bind:value={accessCode} maxlength="40" autocomplete="off" autocapitalize="characters" spellcheck="false" placeholder="XXXX-XXXX-XXXX-XXXX"></Field>
          <div class="actions">
            <button class="btn" class:busy disabled={busy || !passphraseOk || !practiceName.trim() || !deviceLabel.trim()}>{busy ? "Schlüssel werden erzeugt" : "Weiter"}</button>
            <button type="button" class="link" disabled={busy} onclick={() => choose("choose")}>Zurück</button>
          </div>
        </form>

      {:else if step === "sheet" && info}
        <h2>Wiederherstellungsschlüssel</h2>
        <ol class="keyshow" aria-label="Wiederherstellungsschlüssel, 14 Gruppen">
          {#each info.groups as g, i (i)}<li><span>{i + 1}</span><b>{g}</b></li>{/each}
        </ol>
        <div class="msg warning" role="note">
          <strong>Ohne Gerät und ohne dieses Blatt sind die Daten endgültig verloren.</strong>
          Niemand kann sie wiederherstellen, auch nicht der Betreiber von easyPrax. Das Blatt jetzt drucken (oder den Schlüssel sorgfältig abschreiben)
          und bei den wichtigen Unterlagen aufbewahren, getrennt vom Gerät. <strong>Niemals fotografieren</strong>, scannen oder in einer Cloud ablegen.
        </div>
        <div class="actions">
          <button type="button" class="btn" class:busy disabled={busy} onclick={showSheet}>Wiederherstellungsblatt drucken</button>
        </div>
        <Field label="Das Blatt ist gedruckt oder der Schlüssel ist abgeschrieben." check>
          <input type="checkbox" bind:checked={noted}>
        </Field>
        <div class="actions">
          <button type="button" class="btn" disabled={!noted || busy} onclick={() => { error = ""; step = "confirm"; }}>Weiter</button>
          <button type="button" class="link" disabled={busy} onclick={cancelSetup}>Einrichtung abbrechen</button>
        </div>

      {:else if step === "confirm" && info}
        <form onsubmit={confirmSetup}>
          <p>Zur Kontrolle: bitte diese zwei Gruppen vom Wiederherstellungsblatt eintippen.</p>
          <div class="keygroups">
            {#each info.confirm as i (i)}
              <label>Gruppe {i + 1}
                <input type="text" value={answers[i] ?? ""} autocomplete="off" autocapitalize="characters" spellcheck="false" maxlength="8" required
                  oninput={(e) => { answers[i] = normalizeGroup(e.currentTarget.value); e.currentTarget.value = answers[i]; }}>
              </label>
            {/each}
          </div>
          <div class="actions">
            <button class="btn" class:busy disabled={busy || info.confirm.some((i) => (answers[i] ?? "").length !== 4)}>Einrichtung abschließen</button>
            <button type="button" class="link" disabled={busy} onclick={() => { error = ""; answers = {}; step = "sheet"; }}>Zurück zum Schlüssel</button>
          </div>
        </form>
      {/if}
    </div>
    <Dialog bind:open={sheetOpen} title="Wiederherstellungsblatt" big>
      <PdfViewer data={sheetPdf} />
      <div class="actions gap">
        <button type="button" class="btn" onclick={() => printPdf(sheetPdf).catch(() => toast("Das Drucken hat nicht geklappt.", "error"))}>Drucken</button>
        <button type="button" class="btn secondary" onclick={() => (sheetOpen = false)}>Schließen</button>
      </div>
    </Dialog>

  {:else if mode === "join"}
    <div class="card login wide">
      <h1>Gerät hinzufügen</h1>
      {#if error}<p class="msg error" role="alert">{error}</p>{/if}
      {#if checkNumber}
        <p>Diese Prüfzahl muss auch am anderen Gerät stehen. Dort mit „Stimmt überein“ bestätigen.</p>
        <p class="checknumber" aria-label="Prüfzahl">{checkNumber}</p>
        <p class="muted busy" aria-live="polite">Warte auf die Bestätigung am anderen Gerät</p>
        <div class="actions"><button type="button" class="link" onclick={() => choose("choose")}>Abbrechen</button></div>
      {:else}
        <form onsubmit={join}>
          <Hint><ul>
            <li>Am eingerichteten Gerät: Einstellungen → Geräte und Synchronisierung → „Gerät hinzufügen“.</li>
            <li>Den Code von dort hier eintippen.</li>
          </ul></Hint>
          <fieldset class="plain"><legend>Kopplungscode (8 Gruppen)</legend>
            <KeyGroups bind:groups={codeGroups} bind:status={codeStatus} count={PAIRING_GROUPS} prefix="join-code" disabled={busy} />
          </fieldset>
          <details class="vars"><summary>Erweitert</summary>
            <Field label="Adresse des Sync-Servers" id="join-url" help="Nur ändern, wenn die Praxis einen eigenen Server verwendet."><input id="join-url" type="url" bind:value={serverUrl} autocomplete="off"></Field>
          </details>
          <Field label="Name dieses Geräts" id="join-device" help="z. B. „Handy“. So erscheint es in der Geräteliste."><input id="join-device" type="text" bind:value={deviceLabel} required maxlength="100" autocomplete="off"></Field>
          <NewPassphrase bind:value={passphrase} bind:repeat bind:ok={passphraseOk} prefix="join-pp" label="Neues Passwort für dieses Gerät" disabled={busy} />
          <div class="actions">
            <button class="btn" class:busy disabled={busy || !passphraseOk || codeStatus !== "ok" || !deviceLabel.trim() || !serverUrl.trim()}>Verbinden</button>
            <button type="button" class="link" disabled={busy} onclick={() => choose("choose")}>Zurück</button>
          </div>
        </form>
      {/if}
    </div>

  {:else if mode === "backup"}
    <div class="card login wide">
      <h1>Aus Sicherungsdatei wiederherstellen</h1>
      {#if error}<p class="msg error" role="alert">{error}</p>{/if}
      <form onsubmit={restoreBackup}>
        <Hint><ul>
          <li>Stellt alle Klient:innen, Sitzungen, Rechnungen, Termine und Dateien vollständig offline wieder her.</li>
          <li>Sie brauchen Ihre .easyprax-Sicherungsdatei und das gedruckte Wiederherstellungsblatt.</li>
        </ul></Hint>
        {#if !inTauri}
          <Field label="Sicherungsdatei (.easyprax)" id="bk-file">
            <input id="bk-file" type="file" accept=".easyprax" onchange={pickBackupFile}>
            {#if backupName}<small class="muted">{backupName}</small>{/if}
          </Field>
        {/if}
        <fieldset class="plain"><legend>Wiederherstellungsschlüssel (14 Gruppen)</legend>
          <small class="muted fhelp">Der ganze Schlüssel lässt sich auch in das erste Feld einfügen.</small>
          <KeyGroups bind:groups={keyGroups} bind:status={keyStatus} count={RECOVERY_GROUPS} check prefix="bk-key" disabled={busy} />
        </fieldset>
        {#if demo}<p><button type="button" class="link" onclick={demoKey}>Demo-Schlüssel einfüllen</button> <span class="demo">Demo</span></p>{/if}
        <Field label="Name dieses Geräts" id="bk-device"><input id="bk-device" type="text" bind:value={deviceLabel} required maxlength="100" autocomplete="off"></Field>
        <NewPassphrase bind:value={passphrase} bind:repeat bind:ok={passphraseOk} prefix="bk-pp" label="Neues Passwort für dieses Gerät" disabled={busy} />
        <div class="actions">
          <button class="btn" class:busy disabled={busy || !passphraseOk || keyStatus !== "ok" || !deviceLabel.trim()}>{inTauri ? "Sicherungsdatei wählen & wiederherstellen …" : "Wiederherstellen"}</button>
          <button type="button" class="link" disabled={busy} onclick={() => choose("choose")}>Zurück</button>
        </div>
      </form>
    </div>

  {:else}
    <div class="card login wide">
      <h1>Mit Wiederherstellungsschlüssel einrichten</h1>
      {#if error}<p class="msg error" role="alert">{error}</p>{/if}
      <form onsubmit={recover}>
        <details class="vars"><summary>Erweitert</summary>
          <Field label="Adresse des Sync-Servers" id="rc-url" help="Nur ändern, wenn die Praxis einen eigenen Server verwendet."><input id="rc-url" type="url" bind:value={serverUrl} autocomplete="off"></Field>
        </details>
        <fieldset class="plain"><legend>Wiederherstellungsschlüssel (14 Gruppen)</legend>
          <small class="muted fhelp">Der ganze Schlüssel lässt sich auch in das erste Feld einfügen.</small>
          <KeyGroups bind:groups={keyGroups} bind:status={keyStatus} count={RECOVERY_GROUPS} check prefix="rc-key" disabled={busy} />
        </fieldset>
        {#if demo}<p><button type="button" class="link" onclick={demoKey}>Demo-Schlüssel einfüllen</button> <span class="demo">Demo</span></p>{/if}
        <Field label="Name dieses Geräts" id="rc-device"><input id="rc-device" type="text" bind:value={deviceLabel} required maxlength="100" autocomplete="off"></Field>
        <NewPassphrase bind:value={passphrase} bind:repeat bind:ok={passphraseOk} prefix="rc-pp" label="Neues Passwort für dieses Gerät" disabled={busy} />
        <div class="actions">
          <button class="btn" class:busy disabled={busy || !passphraseOk || keyStatus !== "ok" || !deviceLabel.trim()}>{busy ? "Wird wiederhergestellt" : "Wiederherstellen"}</button>
          <button type="button" class="link" disabled={busy} onclick={() => choose("choose")}>Zurück</button>
        </div>
      </form>
    </div>
  {/if}
</main>
