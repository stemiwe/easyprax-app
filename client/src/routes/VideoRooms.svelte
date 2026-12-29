<script lang="ts">
  // Non-client video rooms (7/30/90/365 days) and per-practice video key rotation (/kalender/video).
  import type { MeetRoom, VideoStatus } from "../lib/api";
  import { formatDate } from "../lib/format";
  import { inTauri } from "../lib/env";
  import { core, errorText, list, toast } from "../lib/state.svelte";
  import Dialog from "../lib/components/Dialog.svelte";
  import Field from "../lib/components/Field.svelte";
  import Hint from "../lib/components/Hint.svelte";

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let rooms = $state<MeetRoom[]>([]);
  let status = $state<VideoStatus | null>(null);
  let title = $state("");
  let days = $state<7 | 30 | 90 | 365>(30);
  let rotateOpen = $state(false);
  let copyFallback = $state<{ label: string; url: string } | null>(null);

  async function loadAll(): Promise<void> {
    try {
      [rooms, status] = await Promise.all([list("meet_room"), core("video_status", {})]);
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  async function create(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy || !title.trim()) return;
    busy = "create"; error = "";
    try {
      await core("video_room_create", { title: title.trim(), days });
      title = "";
      toast("Videolink erstellt.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function removeRoom(id: string): Promise<void> {
    if (busy) return;
    busy = id; error = "";
    try {
      await core("video_room_remove", { id });
      toast("Videolink entfernt.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function rotateKey(): Promise<void> {
    if (busy) return;
    busy = "rotate"; error = "";
    try {
      const res = await core("video_rotate_key", {});
      rotateOpen = false;
      toast(
        res.key_registered
          ? "Videotermin-Schlüssel erneuert. Alle bisherigen Links sind ungültig."
          : res.server_denied
            ? "Videotermine sind für diese Praxis am Server nicht freigeschaltet."
            : "Schlüssel erneuert (wird bei der nächsten Synchronisierung übertragen).",
        res.server_denied ? "error" : "ok",
      );
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function copy(text: string, label: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(text);
      copyFallback = null;
      toast(`${label} kopiert.`);
    } catch {
      copyFallback = { label, url: text };
      toast("Automatisches Kopieren nicht möglich – Link wird angezeigt.", "error");
    }
  }

  async function openCall(url: string): Promise<void> {
    if (inTauri) {
      try { await core("open_meet", { url }); } catch (e) { toast(errorText(e), "error"); }
    } else {
      window.open(url, "_blank", "noopener");
    }
  }
</script>

<Hint><ul>
  <li>Videolinks für Personen ohne eigenen Eintrag (z. B. Erstgespräch, Supervision, Angehörige).</li>
  <li>Persönliche Links für bestehende Klient:innen finden Sie direkt bei der jeweiligen Person.</li>
</ul></Hint>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}

<form class="card form" onsubmit={create}>
  <fieldset>
    <legend>Neuen Videolink erstellen</legend>
    <div class="grid">
      <Field label="Bezeichnung" id="vr-title">
        <input id="vr-title" type="text" bind:value={title} required maxlength="200" placeholder="z. B. Erstgespräch Donnerstag" autocomplete="off">
      </Field>
      <Field label="Gültigkeit" id="vr-days">
        <select id="vr-days" bind:value={days}>
          <option value={7}>7 Tage</option>
          <option value={30}>30 Tage</option>
          <option value={90}>90 Tage</option>
          <option value={365}>365 Tage</option>
        </select>
      </Field>
    </div>
  </fieldset>
  <div class="actions"><button class="btn" class:busy={busy === "create"} disabled={!!busy || !title.trim()}>Videolink erstellen</button></div>
</form>

<div class="card scroll">
  <h2>Weitere Videolinks</h2>
  {#if copyFallback}
    <div class="msg warning copy-fallback" role="status">
      <div><strong>{copyFallback.label}</strong> (bitte manuell kopieren):</div>
      <code class="secret">{copyFallback.url}</code>
      <div><button type="button" class="btn small secondary" onclick={() => (copyFallback = null)}>Schließen</button></div>
    </div>
  {/if}
  {#if loading}<p class="muted busy">Wird geladen</p>
  {:else}
    <table class="reflow">
      <thead><tr><th>Bezeichnung</th><th class="num">gültig bis</th><th>Aktionen</th></tr></thead>
      <tbody>
        {#each rooms as r (r.id)}
          <tr class:muted={r.expired}>
            <td>{r.title}{#if r.expired} <span class="tag warn">abgelaufen</span>{/if}</td>
            <td class="num" data-label="gültig bis">{formatDate(r.expires)}</td>
            <td>
              {#if !r.expired && r.therapist_link}
                <button type="button" class="link" onclick={() => openCall(r.therapist_link!)}>Öffnen</button> ·
                <button type="button" class="link" onclick={() => copy(r.client_link!, "Gast-Link")}>Gast-Link kopieren</button> ·
              {/if}
              <button type="button" class="link danger" disabled={busy === r.id} onclick={() => removeRoom(r.id)}>Löschen</button>
            </td>
          </tr>
        {:else}<tr><td colspan="3" class="muted">Noch keine weiteren Videolinks.</td></tr>{/each}
      </tbody>
    </table>
  {/if}
</div>

{#if status}
  <div class="card form">
    <fieldset>
      <legend>Videotermin-Schlüssel dieser Praxis</legend>
      <Hint><ul>
        <li>Jede Praxis signiert ihre Videolinks lokal mit einem eigenen Schlüssel; nur der öffentliche Schlüssel liegt am Server.</li>
        <li>Beim Erneuern werden sofort alle bisherigen Videolinks ungültig.</li>
      </ul></Hint>
      <p>Status: {#if !status.enabled}<span class="muted">Noch kein Schlüssel erzeugt (wird beim ersten Link erstellt).</span>
        {:else if status.key_registered}<span class="tag ok">aktiv am Server registriert</span>
        {:else if status.server_denied}<span class="tag warn">am Server nicht freigeschaltet</span>
        {:else}<span class="tag warn">lokal erzeugt, wartet auf Synchronisierung</span>{/if}</p>
      <div class="actions">
        <button type="button" class="btn secondary" disabled={!!busy || !status.enabled} onclick={() => (rotateOpen = true)}>Schlüssel erneuern …</button>
      </div>
    </fieldset>
  </div>
{/if}

<Dialog bind:open={rotateOpen} title="Videotermin-Schlüssel erneuern?">
  <p>Alle bisher verschickten Videolinks dieser Praxis werden ungültig. Neue Links verwenden sofort den neuen Schlüssel.</p>
  <div class="actions gap">
    <button type="button" class="btn danger" class:busy={busy === "rotate"} disabled={!!busy} onclick={rotateKey}>Schlüssel jetzt erneuern</button>
    <button type="button" class="btn secondary" onclick={() => (rotateOpen = false)}>Abbrechen</button>
  </div>
</Dialog>

<style>
  .copy-fallback { display: flex; flex-direction: column; gap: 6px; }
  .copy-fallback code { word-break: break-all; }
</style>
