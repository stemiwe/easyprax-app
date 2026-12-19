<script lang="ts">
  import logo from "../../assets/logo.svg";
  import { demo } from "../../lib/env";
  import { call } from "../../lib/api";
  import { app, errorText, toast } from "../../lib/state.svelte";
  import { ask } from "../../lib/confirm.svelte";
  import { tapCounter } from "../../lib/update";
  import { checkNow, loadChannel, setChannel, updates } from "../../lib/update.svelte";
  import Hint from "../../lib/components/Hint.svelte";

  let result: { ok: boolean; text: string } | null = $state(null);
  async function search() {
    result = null;
    result = await checkNow();
  }

  // Hidden rc switch (our own test machines only): 5 clicks on the version number.
  $effect(() => { void loadChannel(); });
  const tap = tapCounter(5);
  let channelMsg: { ok: boolean; text: string } | null = $state(null);
  async function versionTap() {
    if (!tap() || updates.channel === "rc") return;
    if (!(await ask("Testversionen (rc) erhalten? Dieses Gerät bekommt dann auch Vorabversionen zum Testen; nicht für Geräte mit echten Daten.", "Testversionen erhalten"))) return;
    channelMsg = await setChannel("rc");
    if (channelMsg.ok) await search();
  }
  async function openSite() {
    try { await call("open_website", {}); } catch (e) { toast(errorText(e), "error"); }
  }
  async function channelOff() {
    channelMsg = await setChannel("stable");
    result = null;
  }
</script>

<Hint><ul>
  <li>Die Daten der Praxis sind auf jedem Gerät verschlüsselt.</li>
  <li>Die Schlüssel liegen nur auf den Geräten und auf dem Wiederherstellungsblatt.</li>
</ul></Hint>
<div class="card form">
  <fieldset><legend>Über easyPrax</legend>
  <p class="brand-login"><img src={logo} alt="" width="56" height="56"><br>easyPrax</p>
  <dl>
    <dt>Version</dt><dd><button type="button" class="versiontap" onclick={versionTap}>{app.state?.version ?? "–"}</button> <span class="muted">(Oberfläche {__APP_VERSION__})</span></dd>
    {#if updates.channel === "rc"}
      <dt>Kanal</dt><dd class="channel">Testversionen (rc) <button type="button" class="btn small secondary" onclick={channelOff}>Ausschalten</button></dd>
    {/if}
    {#if channelMsg}<dt></dt><dd><p class={channelMsg.ok ? "muted" : "msg error"} role={channelMsg.ok ? "status" : "alert"}>{channelMsg.text}</p></dd>{/if}
    <dt>Gerät</dt><dd>{app.state?.device_label ?? "–"}</dd>
    <dt>Praxis</dt><dd>{app.state?.practice_name ?? "–"}</dd>
    <dt>Website</dt><dd><button type="button" class="link" onclick={openSite}>www.easyprax.at</button></dd>
    <dt>Updates</dt><dd>
      <button type="button" class="btn small secondary" disabled={updates.checking} onclick={search}>{updates.checking ? "Wird gesucht …" : "Nach Updates suchen"}</button>
      {#if result}
        <p class={result.ok ? "muted" : "msg error"} role={result.ok ? "status" : "alert"}>{result.text}
          {#if result.ok && updates.info}<button type="button" class="link" onclick={() => (updates.dialog = true)}>{updates.info.installable ? "Jetzt aktualisieren" : "Was ist neu?"}</button>{/if}</p>
      {/if}
    </dd>
    {#if demo}<dt>Modus</dt><dd>Demo im Browser (Mock-Kern): Nichts wird gespeichert.</dd>{/if}
  </dl>
  </fieldset>
</div>

<style>
  /* looks like plain text: the switch is meant to stay hidden */
  .versiontap { background: none; border: 0; padding: 0; margin: 0; font: inherit; color: inherit; cursor: text; }
</style>
