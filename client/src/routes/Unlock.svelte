<script lang="ts">
  import logo from "../assets/logo.svg";
  import { call } from "../lib/api";
  import { app, errorText, setAppState } from "../lib/state.svelte";
  import Field from "../lib/components/Field.svelte";
  import PasswordInput from "../lib/components/PasswordInput.svelte";
  import Hint from "../lib/components/Hint.svelte";

  let passphrase = $state("");
  let busy = $state(false);
  let error = $state("");

  async function unlock(e: SubmitEvent): Promise<void> {
    e.preventDefault();
    if (!passphrase || busy) return;
    busy = true; error = "";
    const typed = passphrase;
    passphrase = "";
    try {
      setAppState(await call("unlock", { passphrase: typed }));
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<main>
  <form class="card login" onsubmit={unlock}>
    <p class="brand-login"><img src={logo} alt="" width="56" height="56"><br>easyPrax</p>
    <h1>Entsperren</h1>
    {#if app.state?.device_label}<p class="muted">Gerät: {app.state.device_label}</p>{/if}
    {#if error}<p class="msg error" role="alert">{error}</p>{/if}
    <Field label="Passwort" id="unlock-pp">
      <PasswordInput id="unlock-pp" bind:value={passphrase} focus disabled={busy} />
    </Field>
    <button class="btn block" class:busy disabled={busy || !passphrase}>{busy ? "Wird entsperrt" : "Entsperren"}</button>
    <Hint><ul>
      <li>Die Daten auf diesem Gerät sind verschlüsselt.</li>
      <li>Entsperren dauert etwa eine Sekunde.</li>
    </ul></Hint>
  </form>
</main>
