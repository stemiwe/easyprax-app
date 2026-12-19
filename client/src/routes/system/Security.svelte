<script lang="ts">
  import type { DiskCheck } from "../../lib/api";
  import { app, core, errorText, setAppState, toast } from "../../lib/state.svelte";
  import DiskWarnings from "../../lib/components/DiskWarnings.svelte";
  import Field from "../../lib/components/Field.svelte";
  import NewPassphrase from "../../lib/components/NewPassphrase.svelte";
  import PasswordInput from "../../lib/components/PasswordInput.svelte";
  import Hint from "../../lib/components/Hint.svelte";

  let disk = $state<DiskCheck | null>(null);
  let busy = $state("");
  let error = $state("");
  let minutes = $state<number | null>(app.state?.auto_lock_minutes ?? 15);
  let oldPass = $state("");
  let newPass = $state("");
  let repeat = $state("");
  let passOk = $state(false);

  async function check(again = false): Promise<void> {
    busy = "disk"; error = "";
    try {
      disk = await core("disk_check", {});
      if (again) toast(!disk.supported ? "Die Verschlüsselung dieses Geräts konnte nicht geprüft werden." : disk.warnings.length ? "Geprüft: Die Hinweise bestehen weiter." : "Geprüft: alles verschlüsselt.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
  void check();

  async function ack(): Promise<void> {
    busy = "ack";
    try { disk = await core("disk_check_ack", {}); } catch (e) { error = errorText(e); } finally { busy = ""; }
  }

  async function saveLock(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    if (!minutes || !Number.isInteger(minutes) || minutes < 1 || minutes > 240) { error = "Automatisch sperren: bitte 1 bis 240 Minuten eingeben."; return; }
    busy = "lock"; error = "";
    try {
      setAppState(await core("set_auto_lock", { minutes }));
      toast("Gespeichert.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function changePass(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy || !passOk || !oldPass) return;
    busy = "pass"; error = "";
    const [o, n] = [oldPass, newPass];
    oldPass = ""; newPass = ""; repeat = "";
    try {
      await core("change_passphrase", { old: o, new: n });
      toast("Das Passwort wurde geändert.");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<ul class="explain muted">
  <li>Alles hier gilt nur für dieses Gerät: Verschlüsselung der Festplatte, automatisches Sperren und das Passwort.</li>
  <li>Das Passwort schützt die Schlüssel auf diesem Gerät; der Wiederherstellungsschlüssel bleibt derselbe.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="card form">
<fieldset><legend>Verschlüsselung dieses Geräts</legend>
{#if !disk}<p class="muted busy">Wird geprüft</p>
{:else if !disk.supported}<p class="msg warning" role="alert"><strong>Die Verschlüsselung dieses Geräts konnte nicht geprüft werden.</strong>
    Bitte selbst sicherstellen, dass Festplatte und Auslagerung (Swap) verschlüsselt sind.</p>
{:else if disk.warnings.length}
  <DiskWarnings check={disk} onack={ack} busy={!!busy} />
  {#if disk.acknowledged}<p class="muted">Zur Kenntnis genommen. Der Hinweis erscheint nach 30 Tagen wieder auf dem Dashboard.</p>{/if}
{:else}<p class="msg">Festplatte, Auslagerung (Swap) und Ruhezustand sind verschlüsselt.</p>{/if}
<div class="actions"><button type="button" class="btn small secondary" class:busy={busy === "disk"} disabled={!!busy} onclick={() => check(true)}>Erneut prüfen</button></div>
</fieldset>
</div>

<form class="card form" onsubmit={saveLock} novalidate>
  <fieldset><legend>Automatisch sperren</legend>
  <Field label="Sperren nach (Minuten ohne Eingabe)" id="sec-lock" help={["Danach wird das Passwort wieder gebraucht.", "Beim Sperren werden die Schlüssel aus dem Arbeitsspeicher gelöscht."]}>
    <input id="sec-lock" type="number" min="1" max="240" step="1" inputmode="numeric" bind:value={minutes}></Field>
  </fieldset>
  <div class="actions"><button class="btn secondary" class:busy={busy === "lock"} disabled={!!busy}>Speichern</button></div>
</form>

<form class="card form" onsubmit={changePass} novalidate>
  <fieldset><legend>Passwort ändern</legend>
  <Hint><ul>
    <li>Das Passwort gilt nur für dieses Gerät.</li>
    <li>Der Wiederherstellungsschlüssel bleibt derselbe.</li>
  </ul></Hint>
  <Field label="Bisheriges Passwort" id="sec-old"><PasswordInput id="sec-old" bind:value={oldPass} disabled={busy === "pass"} /></Field>
  <NewPassphrase bind:value={newPass} bind:repeat bind:ok={passOk} prefix="sec-new" label="Neues Passwort" disabled={busy === "pass"} />
  </fieldset>
  <div class="actions"><button class="btn" class:busy={busy === "pass"} disabled={!!busy || !passOk || !oldPass}>Passwort ändern</button></div>
</form>
