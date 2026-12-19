<script lang="ts">
  import { DEFAULT_SERVER_URL } from "../../lib/env";
  import { formatDateTime } from "../../lib/format";
  import { app, core, errorText, refreshSync, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";

  let url = $state(app.sync?.server_url || DEFAULT_SERVER_URL);
  let accessCode = $state("");
  let busy = $state("");
  let error = $state("");
  let loaded = !!app.sync;
  const s = $derived(app.sync);
  const STATE: Record<string, string> = { off: "aus", idle: "verbunden, alles übertragen", syncing: "überträgt gerade", offline: "Server nicht erreichbar", error: "Fehler" };

  $effect(() => { if (!loaded && app.sync) { loaded = true; url = app.sync.server_url || DEFAULT_SERVER_URL; } });
  void refreshSync();

  async function run(name: string, fn: () => Promise<unknown>, done: string): Promise<void> {
    if (busy) return;
    busy = name; error = "";
    try {
      app.sync = (await fn()) as typeof app.sync;
      if (app.sync?.state === "offline" || app.sync?.state === "error") error = app.sync.error;
      else toast(done);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<ul class="explain muted">
  <li>Der Sync-Server speichert nur verschlüsselte Daten: Er kann nichts lesen, weder Namen noch Rechnungen noch Notizen.</li>
  <li>Ohne Server arbeitet die Anwendung ganz normal auf diesem Gerät weiter.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if s?.update_needed}<p class="msg warning">Ein anderes Gerät arbeitet schon mit einer neueren Version: Bitte easyPrax aktualisieren, damit alle Änderungen ankommen.</p>{/if}
<div class="card form">
  <fieldset><legend>Synchronisierung</legend>
  {#if !s}<p class="muted busy">Wird geladen</p>
  {:else}
    <dl class="wide">
      <dt>Status</dt><dd><span class="syncdot" data-state={s.state}><i aria-hidden="true"></i>{STATE[s.state]}</span>{#if s.error}<br><span class="muted">{s.error}</span>{/if}</dd>
      <dt>Server</dt><dd>{s.server_url || "–"}</dd>
      <dt>Zuletzt synchronisiert</dt><dd>{formatDateTime(s.last_sync) || "noch nie"}</dd>
      <dt>Ausstehende Änderungen</dt><dd>{s.pending}</dd>
      <dt>Geräte</dt><dd>{s.devices}</dd>
    </dl>
    {#if s.state === "off"}
      <div class="form gap">
        <Field label="Zugangscode" id="sy-code" help={["Nur beim ersten Verbinden einer neuen Praxis nötig.", "Den Code erhalten Sie von easyPrax."]}>
          <input id="sy-code" type="text" bind:value={accessCode} maxlength="40" autocomplete="off" autocapitalize="characters" spellcheck="false" placeholder="XXXX-XXXX-XXXX-XXXX"></Field>
      </div>
    {/if}
    <div class="actions gap">
      {#if s.state === "off"}
        <button type="button" class="btn" class:busy={busy === "on"} disabled={!!busy || !DEFAULT_SERVER_URL} onclick={() => run("on", () => core("sync_configure", { server_url: DEFAULT_SERVER_URL, access_code: accessCode.trim() }), "Synchronisierung eingeschaltet.")}>Synchronisierung einschalten</button>
      {:else}
        <button type="button" class="btn" class:busy={busy === "now"} disabled={!!busy} onclick={() => run("now", () => core("sync_now", {}), "Synchronisiert.")}>Jetzt synchronisieren</button>
      {/if}
    </div>
  {/if}
  </fieldset>
</div>
<details class="vars">
  <summary>Erweitert</summary>
  <form class="card form" onsubmit={(e) => { e.preventDefault(); void run("url", () => core("sync_configure", { server_url: url.trim(), access_code: accessCode.trim() }), url.trim() ? "Server gespeichert." : "Synchronisierung ausgeschaltet."); }}>
    <fieldset><legend>Eigener Sync-Server</legend>
    <Field label="Adresse des Sync-Servers" id="sy-url" help={[`Standard: ${DEFAULT_SERVER_URL}`, "Nur für einen eigenen Server ändern.", "Leer = Synchronisierung aus."]}>
      <input id="sy-url" type="url" bind:value={url} placeholder={DEFAULT_SERVER_URL} autocomplete="off" autocapitalize="off"></Field>
    </fieldset>
    <div class="actions"><button class="btn secondary" class:busy={busy === "url"} disabled={!!busy}>Speichern</button></div>
  </form>
</details>
