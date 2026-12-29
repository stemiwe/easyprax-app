<script lang="ts">
  import type { Practice } from "../../lib/api";
  import { isEmail } from "../../lib/format";
  import { app, core, errorText, loadPractice, save, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";
  import PasswordInput from "../../lib/components/PasswordInput.svelte";
  import Hint from "../../lib/components/Hint.svelte";

  const p = app.practice!;
  let f = $state({
    sender_name: p.sender_name, sender_email: p.sender_email, smtp_host: p.smtp_host, smtp_port: p.smtp_port as number | null,
    smtp_security: p.smtp_security, smtp_user: p.smtp_user, mail_copy: p.mail_copy,
    mail_signature: p.mail_signature ?? "",
  });
  let password = $state(""); // only sent when typed
  let passwordSet = $state(!!p.smtp_password_set);
  let testTo = $state(p.sender_email);
  let busy = $state("");
  let error = $state("");
  let detectHint = $state("");
  let errors = $state<Record<string, string>>({});

  function security(next: Practice["smtp_security"]): void {
    f.smtp_security = next;
    if (f.smtp_port === 587 || f.smtp_port === 465 || !f.smtp_port) f.smtp_port = next === "tls" ? 465 : 587;
  }

  async function detectSmtp(silent = false): Promise<void> {
    if (busy) return;
    const addr = f.sender_email.trim();
    if (!isEmail(addr)) {
      if (!silent) error = "Bitte zuerst eine gültige Absender-Adresse eingeben.";
      return;
    }
    busy = "detect"; error = ""; detectHint = "";
    try {
      const res = await core("smtp_detect", { email: addr });
      if (res.found) {
        f.smtp_host = res.host;
        f.smtp_port = res.port;
        f.smtp_security = res.security;
        if (!f.smtp_user.trim()) f.smtp_user = res.user || addr;
        detectHint = res.hint || "";
        toast(`SMTP-Einstellungen erkannt (${res.provider || res.host}: ${res.host}, Port ${res.port}).`);
      } else if (!silent) {
        detectHint = res.hint;
        toast(res.hint || "Keine automatischen SMTP-Einstellungen gefunden.", "error");
      }
    } catch (err) {
      if (!silent) error = errorText(err);
    } finally {
      busy = "";
    }
  }

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    if (!isEmail(f.sender_email.trim())) e.sender_email = "Bitte eine gültige E-Mail-Adresse eingeben.";
    if (!f.smtp_port || !Number.isInteger(f.smtp_port) || f.smtp_port < 1 || f.smtp_port > 65535) e.smtp_port = "Bitte einen Port eingeben (587 oder 465).";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = "save"; error = "";
    const fields: Partial<Practice> = { ...f, smtp_port: f.smtp_port!, sender_email: f.sender_email.trim(), smtp_host: f.smtp_host.trim(), smtp_user: f.smtp_user.trim() };
    if (password) fields.smtp_password = password;
    password = "";
    try {
      const saved = await save("practice", fields);
      passwordSet = !!saved.smtp_password_set;
      await loadPractice();
      toast("E-Mail-Versand gespeichert.");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = "";
    }
  }

  async function test(): Promise<void> {
    if (busy) return;
    if (!isEmail(testTo.trim())) { error = "Testmail: bitte eine gültige E-Mail-Adresse eingeben."; return; }
    busy = "test"; error = "";
    try {
      await core("smtp_test", { to: testTo.trim() });
      toast(`Testmail an ${testTo.trim()} wurde an den Mailserver übergeben.`);
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = "";
    }
  }
</script>

<ul class="explain muted">
  <li>Rechnungen gehen direkt von diesem Gerät über das Postfach der Praxis hinaus (SMTP).</li>
  <li>Die Zugangsdaten werden verschlüsselt gespeichert und mit den anderen Geräten der Praxis synchronisiert.</li>
  <li>Was verschickt wurde, steht unten im E-Mail-Protokoll.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<form class="card form" onsubmit={submit} novalidate>
  <fieldset><legend>Absender</legend>
  <Field label="Absender-Name" id="m-name"><input id="m-name" type="text" bind:value={f.sender_name} maxlength="200" autocomplete="off"></Field>
  <Field label="Absender-Adresse" id="m-from" error={errors.sender_email}>
    <div class="detect-row">
      <input id="m-from" type="email" bind:value={f.sender_email} autocomplete="off" autocapitalize="off"
        onblur={() => { if (!f.smtp_host.trim() && isEmail(f.sender_email.trim())) void detectSmtp(true); }}>
      <button type="button" class="btn small secondary" class:busy={busy === "detect"} disabled={!!busy || !isEmail(f.sender_email.trim())} onclick={() => detectSmtp(false)}>SMTP erkennen</button>
    </div>
  </Field>
  {#if detectHint}<p class="msg warning" role="note">{detectHint}</p>{/if}
  </fieldset>
  <fieldset><legend>Mailserver</legend>
  <div class="inline-fields">
    <Field label="Mailserver (SMTP)" id="m-host"><input id="m-host" type="text" bind:value={f.smtp_host} placeholder="z. B. mail.example.at" autocomplete="off" autocapitalize="off"></Field>
    <Field label="Verschlüsselung" id="m-sec">
      <select id="m-sec" value={f.smtp_security} onchange={(e) => security(e.currentTarget.value as Practice["smtp_security"])}>
        <option value="starttls">STARTTLS (Port 587)</option><option value="tls">TLS (Port 465)</option></select>
    </Field>
    <Field label="Port" id="m-port" error={errors.smtp_port}><input id="m-port" type="number" min="1" max="65535" step="1" inputmode="numeric" bind:value={f.smtp_port}></Field>
  </div>
  <Field label="Benutzername" id="m-user"><input id="m-user" type="text" bind:value={f.smtp_user} autocomplete="off" autocapitalize="off"></Field>
  <Field label="Passwort" id="m-pw" help={passwordSet ? ["Ein Passwort ist gespeichert.", "Leer lassen = unverändert.", "Es wird nie wieder angezeigt."] : "Noch kein Passwort gespeichert."}>
    <PasswordInput id="m-pw" bind:value={password} placeholder={passwordSet ? "gespeichert" : ""} />
  </Field>
  </fieldset>
  <fieldset><legend>Kopie und Signatur</legend>
  <Field label="Kopie an mich" check help="Jede E-Mail der Anwendung geht als Blindkopie (BCC) auch an die Absender-Adresse der Praxis.">
    <input type="checkbox" bind:checked={f.mail_copy}></Field>
  <Field label="Signatur" id="m-sig" help={["Steht unter jeder Mail aus easyPrax (Rechnungen, Informationen, Testmail), auch bei „Als Mail öffnen“.", "Darüber kommt die übliche Trennzeile „-- “.", "Nur Text; leer = keine Signatur."]}>
    <textarea id="m-sig" rows="5" bind:value={f.mail_signature} maxlength="2000"></textarea></Field>
  </fieldset>
  <div class="actions"><button class="btn" class:busy={busy === "save"} disabled={!!busy}>Speichern</button></div>
</form>

<form class="card form" onsubmit={(e) => { e.preventDefault(); void test(); }}>
  <fieldset><legend>Testmail senden</legend>
  <Hint>Schickt eine kurze Testmail mit den gespeicherten Einstellungen (vorher speichern).</Hint>
  <Field label="An" id="m-test"><input id="m-test" type="email" bind:value={testTo} autocomplete="off" autocapitalize="off"></Field>
  </fieldset>
  <div class="actions"><button class="btn secondary" class:busy={busy === "test"} disabled={!!busy}>Testmail senden</button></div>
</form>

<style>
  .detect-row { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .detect-row input { flex: 1 1 220px; }
</style>
