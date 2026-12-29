<script lang="ts">
  // Devices of the practice, renaming, and pairing a new device: code + QR, then the 6-digit check number.
  import { onDestroy } from "svelte";
  import type { Device, PairingOffer, PairingState } from "../../lib/api";
  import { formatDate } from "../../lib/format";
  import { GROUP_LENGTH, RECOVERY_GROUPS, joinGroups, normalizeKeyText } from "../../lib/recovery";
  import { app, core, errorText, refreshSync, toast } from "../../lib/state.svelte";
  import Dialog from "../../lib/components/Dialog.svelte";
  import Hint from "../../lib/components/Hint.svelte";
  import KeyGroups from "../../lib/components/KeyGroups.svelte";

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let devices = $state<Device[]>([]);
  let renaming = $state("");
  let label = $state("");

  // Revoke device / rotate practice key dialogs
  let revokeTarget = $state<Device | null>(null);
  let revokeOpen = $state(false);
  let rotateOpen = $state(false);
  let rkGroups = $state<string[]>([]);
  let rkStatus = $state<"incomplete" | "bad" | "checksum" | "ok">("incomplete");
  let rotError = $state("");

  let pairOpen = $state(false);
  let offer = $state<PairingOffer | null>(null);
  let pairing = $state<PairingState | null>(null);
  let pairError = $state("");
  let secondsLeft = $state(0);
  let poll: ReturnType<typeof setInterval> | null = null;
  let tick: ReturnType<typeof setInterval> | null = null;

  async function loadAll(): Promise<void> {
    try {
      devices = await core("devices", {});
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  async function rename(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy || !label.trim()) return;
    busy = true; error = "";
    try {
      await core("device_rename", { id: renaming, label: label.trim() });
      renaming = "";
      toast("Gerät umbenannt.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  // ---- pairing ----

  const codeGroups = $derived.by(() => {
    const text = normalizeKeyText(offer?.code ?? "");
    const out: string[] = [];
    for (let i = 0; i < text.length; i += GROUP_LENGTH) out.push(text.slice(i, i + GROUP_LENGTH));
    return out;
  });
  // The QR code is SVG from the core; it is shown as an image so nothing in it can run or load anything.
  const qrUrl = $derived(offer ? `data:image/svg+xml;base64,${btoa(unescape(encodeURIComponent(offer.qr_svg)))}` : "");

  function stop(): void {
    if (poll) clearInterval(poll);
    if (tick) clearInterval(tick);
    poll = tick = null;
  }
  onDestroy(() => { stop(); rkGroups = []; });

  async function startPairing(): Promise<void> {
    if (busy) return;
    busy = true; error = ""; pairError = "";
    stop();
    try {
      offer = await core("pairing_start", {});
      pairing = { state: "waiting", check_number: "" };
      pairOpen = true;
      const countdown = () => { secondsLeft = Math.max(0, Math.round((Date.parse(offer!.expires_at) - Date.now()) / 1000)); };
      countdown();
      tick = setInterval(countdown, 1000);
      poll = setInterval(pollState, 2000);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function pollState(): Promise<void> {
    try {
      pairing = await core("pairing_state", {});
      if (pairing.state === "done" || pairing.state === "expired") stop();
      if (pairing.state === "done") await finished();
    } catch (e) {
      stop();
      pairError = errorText(e);
    }
  }

  async function decide(accept: boolean): Promise<void> {
    if (busy) return;
    busy = true; pairError = "";
    try {
      pairing = await core("pairing_confirm", { accept });
      stop();
      if (pairing.state === "done") await finished();
      else pairOpen = false;
    } catch (e) {
      pairError = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function finished(): Promise<void> {
    toast("Das neue Gerät gehört jetzt zur Praxis.");
    await Promise.all([loadAll(), refreshSync()]);
  }

  function openRevoke(d: Device): void {
    revokeTarget = d; rkGroups = []; rkStatus = "incomplete"; rotError = ""; revokeOpen = true;
  }

  function openRotate(): void {
    rkGroups = []; rkStatus = "incomplete"; rotError = ""; rotateOpen = true;
  }

  async function confirmRevoke(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy || !revokeTarget || rkStatus !== "ok") return;
    busy = true; rotError = "";
    const key = joinGroups(rkGroups);
    try {
      const res = await core("device_revoke", { id: revokeTarget.id, recovery_key: key });
      rkGroups = [];
      revokeOpen = false;
      toast(`Gerät entfernt. Praxisschlüssel auf Epoche ${res.epoch} erneuert.`);
      await Promise.all([loadAll(), refreshSync()]);
    } catch (e) {
      rotError = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function confirmRotate(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy || rkStatus !== "ok") return;
    busy = true; rotError = "";
    const key = joinGroups(rkGroups);
    try {
      const res = await core("rotate_key", { recovery_key: key });
      rkGroups = [];
      rotateOpen = false;
      toast(`Praxisschlüssel auf Epoche ${res.epoch} erneuert.`);
      await Promise.all([loadAll(), refreshSync()]);
    } catch (e) {
      rotError = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function compactServer(): Promise<void> {
    if (busy) return;
    busy = true; error = "";
    try {
      const r = await core("sync_compact", {});
      toast(`Sync-Server bereinigt (${r.dropped_envelopes} alte Pakete, ${r.dropped_blobs} ungenutzte Dateien entfernt).`);
      await refreshSync();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  $effect(() => {
    if (!revokeOpen && !rotateOpen) {
      rkGroups = [];
      rkStatus = "incomplete";
      rotError = "";
    }
  });

  $effect(() => {
    // Closing the dialog while a pairing waits ends it.
    if (!pairOpen && offer) {
      const open = pairing?.state === "waiting" || pairing?.state === "confirm";
      stop(); offer = null;
      if (open) core("pairing_cancel", {}).catch(() => {});
    }
  });
  const clock = $derived(`${Math.floor(secondsLeft / 60)}:${String(secondsLeft % 60).padStart(2, "0")}`);
</script>

<Hint><ul>
  <li>Jedes Gerät hat eigene Schlüssel und ein eigenes Passwort.</li>
  <li>Die Daten gehen verschlüsselt über den Sync-Server von Gerät zu Gerät.</li>
</ul></Hint>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if app.sync?.state === "off"}<p class="msg warning">Für ein zweites Gerät muss zuerst oben die Synchronisierung eingerichtet sein.</p>{/if}
<div class="card form scroll">
  <fieldset><legend>Geräte</legend>
  {#if loading}<p class="muted busy">Wird geladen</p>
  {:else}
    <table class="reflow">
      <thead><tr><th>Gerät</th><th>Rolle</th><th class="num">Version</th><th class="num">hinzugefügt</th><th>Aktionen</th></tr></thead>
      <tbody>
        {#each devices as d (d.id)}
          <tr class:muted={d.revoked}>
            <td>{#if renaming === d.id}
                <form class="paid-form" onsubmit={rename}><input type="text" bind:value={label} maxlength="100" required autocomplete="off" aria-label="Name des Geräts">
                  <button class="btn small" disabled={busy}>Speichern</button> <button type="button" class="link" onclick={() => (renaming = "")}>Abbrechen</button></form>
              {:else}{d.label}{#if d.this_device} <span class="tag ok">dieses Gerät</span>{/if}{#if d.revoked} <span class="tag warn">entfernt</span>{/if}{/if}</td>
            <td data-label="Rolle">{d.role === "admin" ? "Verwaltung" : "Mitglied"}</td>
            <td class="num" data-label="Version">{d.version || "vor 0.3"}{#if d.outdated} <span class="tag warn">bitte aktualisieren</span>{/if}</td>
            <td class="num" data-label="hinzugefügt">{formatDate(d.added_at)}</td>
            <td>{#if renaming !== d.id && !d.revoked}
              <button type="button" class="link" onclick={() => { renaming = d.id; label = d.label; }}>umbenennen</button>
              {#if !d.this_device} · <button type="button" class="link danger" onclick={() => openRevoke(d)}>entfernen</button>{/if}
            {/if}</td>
          </tr>
        {:else}<tr><td colspan="5" class="muted">Keine Geräte.</td></tr>{/each}
      </tbody>
    </table>
  {/if}
  {#if app.sync?.epoch}<p class="muted">Praxisschlüssel: Epoche {app.sync.epoch}</p>{/if}
  <div class="actions">
    <button type="button" class="btn" class:busy disabled={busy} onclick={startPairing}>Gerät hinzufügen</button>
    <button type="button" class="btn secondary" disabled={busy} onclick={openRotate}>Praxisschlüssel erneuern …</button>
    {#if app.sync && app.sync.state !== "off"}
      <button type="button" class="btn secondary" class:busy disabled={busy} onclick={compactServer}>Sync-Server bereinigen</button>
    {/if}
  </div>
  </fieldset>
</div>

<Dialog bind:open={revokeOpen} title={revokeTarget ? `Gerät „${revokeTarget.label}“ entfernen` : "Gerät entfernen"}>
  {#if rotError}<p class="msg error" role="alert">{rotError}</p>{/if}
  <div class="msg warning" role="note">
    Das Gerät verliert sofort den Zugang zum Sync-Server und erhält den neuen Praxisschlüssel nicht mehr.
    <strong>Daten, die bereits auf dem Gerät gespeichert sind, bleiben dort</strong> – der Schlüsselwechsel schützt alle zukünftigen Daten.
  </div>
  <form onsubmit={confirmRevoke}>
    <fieldset class="plain"><legend>Wiederherstellungsschlüssel (14 Gruppen)</legend>
      <small class="muted fhelp">Nötig, damit Ihr gedrucktes Wiederherstellungsblatt auch den neuen Praxisschlüssel öffnen kann.</small>
      <KeyGroups bind:groups={rkGroups} bind:status={rkStatus} count={RECOVERY_GROUPS} check prefix="rev-rk" disabled={busy} />
    </fieldset>
    <div class="actions gap">
      <button class="btn danger" class:busy disabled={busy || rkStatus !== "ok"}>Gerät entfernen & Schlüssel erneuern</button>
      <button type="button" class="btn secondary" onclick={() => (revokeOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={rotateOpen} title="Praxisschlüssel erneuern">
  {#if rotError}<p class="msg error" role="alert">{rotError}</p>{/if}
  <p>Erzeugt einen neuen Praxisschlüssel (nächste Epoche) für alle aktiven Geräte. Bestehende Daten bleiben lesbar; neue Änderungen werden mit dem neuen Schlüssel verschlüsselt.</p>
  <form onsubmit={confirmRotate}>
    <fieldset class="plain"><legend>Wiederherstellungsschlüssel (14 Gruppen)</legend>
      <small class="muted fhelp">Nötig, damit Ihr Wiederherstellungsblatt auch den neuen Praxisschlüssel öffnen kann.</small>
      <KeyGroups bind:groups={rkGroups} bind:status={rkStatus} count={RECOVERY_GROUPS} check prefix="rot-rk" disabled={busy} />
    </fieldset>
    <div class="actions gap">
      <button class="btn" class:busy disabled={busy || rkStatus !== "ok"}>Schlüssel erneuern</button>
      <button type="button" class="btn secondary" onclick={() => (rotateOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={pairOpen} title="Gerät hinzufügen">
  {#if pairError}<p class="msg error" role="alert">{pairError}</p>{/if}
  {#if offer && pairing?.state === "waiting"}
    <p>Am neuen Gerät easyPrax starten, „Gerät zu bestehender Praxis hinzufügen“ wählen und diesen Code eintippen oder den QR-Code scannen.</p>
    <ol class="keyshow" aria-label="Kopplungscode, 8 Gruppen">{#each codeGroups as g, i (i)}<li><span>{i + 1}</span><b>{g}</b></li>{/each}</ol>
    <img class="qr" src={qrUrl} alt="QR-Code mit dem Kopplungscode" width="200" height="200">
    <p class="muted busy" aria-live="polite">Gültig noch {clock} Minuten · warte auf das neue Gerät</p>
    <div class="actions"><button type="button" class="btn secondary" onclick={() => (pairOpen = false)}>Abbrechen</button></div>
  {:else if pairing?.state === "confirm"}
    <p>Das neue Gerät hat sich gemeldet. Steht dort dieselbe Prüfzahl?</p>
    <p class="checknumber" aria-label="Prüfzahl">{pairing.check_number}</p>
    <p class="muted">Nur bestätigen, wenn die Zahl auf beiden Geräten gleich ist: Sonst hat sich jemand dazwischengeschaltet.</p>
    <div class="actions">
      <button type="button" class="btn" class:busy disabled={busy} onclick={() => decide(true)}>Stimmt überein</button>
      <button type="button" class="btn secondary" disabled={busy} onclick={() => decide(false)}>Abbrechen</button>
    </div>
  {:else if pairing?.state === "done"}
    <p class="msg">Das neue Gerät gehört jetzt zur Praxis und holt sich die Daten.</p>
    <div class="actions"><button type="button" class="btn" onclick={() => (pairOpen = false)}>Fertig</button></div>
  {:else}
    <p class="msg error">Der Code ist abgelaufen oder die Kopplung wurde abgebrochen.</p>
    <div class="actions"><button type="button" class="btn" disabled={busy} onclick={startPairing}>Neuen Code erzeugen</button>
      <button type="button" class="btn secondary" onclick={() => (pairOpen = false)}>Schließen</button></div>
  {/if}
</Dialog>
