<script lang="ts">
  // Per-client video link card (meet.easyprax.at v2 per-practice Ed25519 keys).
  import type { Client, VideoLinks } from "../api";
  import { formatDate } from "../format";
  import { inTauri } from "../env";
  import { core, errorText, term, toast } from "../state.svelte";
  import Dialog from "./Dialog.svelte";
  import Hint from "./Hint.svelte";

  let { client, onchange }: { client: Client; onchange: () => void } = $props();

  let busy = $state("");
  let error = $state("");
  let links = $state<VideoLinks | null>(null);
  let replaceOpen = $state(false);
  let removeOpen = $state(false);
  let copyFallback = $state<{ label: string; url: string } | null>(null);

  $effect(() => { links = client.video_links ?? null; copyFallback = null; });

  async function createLink(): Promise<void> {
    if (busy) return;
    busy = "create"; error = "";
    try {
      const res = await core("video_client_create", { client_id: client.id });
      links = { therapist: res.therapist, client: res.client, expires: res.expires };
      replaceOpen = false;
      toast(
        res.key_registered
          ? "Videolink erstellt."
          : res.server_denied
            ? "Videotermine sind für diese Praxis am Server nicht freigeschaltet."
            : "Videolink erstellt (Schlüssel wird bei der nächsten Synchronisierung übertragen).",
        res.server_denied ? "error" : "ok",
      );
      onchange();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function removeLink(): Promise<void> {
    if (busy) return;
    busy = "remove"; error = "";
    try {
      await core("video_client_remove", { client_id: client.id });
      links = null;
      removeOpen = false;
      toast("Videolink entfernt.");
      onchange();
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
      toast("Automatisches Kopieren nicht möglich – Link wird unten angezeigt.", "error");
    }
  }

  async function openCall(url: string): Promise<void> {
    if (inTauri) {
      try { await core("open_meet", { url }); } catch (e) { toast(errorText(e), "error"); }
    } else {
      window.open(url, "_blank", "noopener");
    }
  }

  async function sendMail(mode: "smtp" | "program"): Promise<void> {
    if (busy) return;
    busy = mode; error = "";
    try {
      const res = await core("video_client_send", { client_id: client.id, mode });
      toast(mode === "program" ? "E-Mail im Mailprogramm geöffnet." : `Videolink an ${res.to} gesendet.`);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<div class="card">
  <Hint><ul>
    <li>Direkte verschlüsselte Videoverbindung über meet.easyprax.at (ohne Konto, direkt im Browser).</li>
    <li>Ein neuer Link macht den bisherigen sofort unbrauchbar.</li>
  </ul></Hint>
  {#if error}<p class="msg error" role="alert">{error}</p>{/if}
  {#if links}
    <p class="muted">Gültig bis <strong>{formatDate(links.expires)}</strong></p>
    <div class="actions gap">
      <button type="button" class="btn" onclick={() => openCall(links!.therapist)}>Videotermin öffnen (Therapeut:in)</button>
      <button type="button" class="btn secondary" onclick={() => copy(links!.therapist, "Therapeut:innen-Link")}>Eigenen Link kopieren</button>
    </div>
    <div class="actions gap">
      <button type="button" class="btn secondary" onclick={() => copy(links!.client, term("Klient:innen-Link"))}>{term("Klient:innen-Link")} kopieren</button>
      <button type="button" class="btn secondary" class:busy={busy === "smtp"} disabled={!!busy || !client.email} onclick={() => sendMail("smtp")}>Per E-Mail senden</button>
      <button type="button" class="btn secondary" class:busy={busy === "program"} disabled={!!busy} onclick={() => sendMail("program")}>Als Mail öffnen</button>
    </div>
    {#if copyFallback}
      <div class="msg warning copy-fallback" role="status">
        <div><strong>{copyFallback.label}</strong> (bitte manuell kopieren):</div>
        <code class="secret">{copyFallback.url}</code>
        <div><button type="button" class="btn small secondary" onclick={() => (copyFallback = null)}>Schließen</button></div>
      </div>
    {/if}
    <div class="actions gap">
      <button type="button" class="link" disabled={!!busy} onclick={() => (replaceOpen = true)}>Neuen Link erstellen</button>
      <button type="button" class="link danger" disabled={!!busy} onclick={() => (removeOpen = true)}>Link entfernen</button>
    </div>
  {:else}
    <p class="muted">Für diese Person gibt es noch keinen Videolink.</p>
    <div class="actions">
      <button type="button" class="btn" class:busy={busy === "create"} disabled={!!busy} onclick={createLink}>Videolink erstellen</button>
    </div>
  {/if}
</div>

<Dialog bind:open={replaceOpen} title="Neuen Videolink erstellen?">
  <p>Der bisherige Videolink dieser Person wird damit ungültig. Die Person braucht dann den neuen Link.</p>
  <div class="actions gap">
    <button type="button" class="btn" class:busy={busy === "create"} disabled={!!busy} onclick={createLink}>Neuen Link erstellen</button>
    <button type="button" class="btn secondary" onclick={() => (replaceOpen = false)}>Abbrechen</button>
  </div>
</Dialog>

<Dialog bind:open={removeOpen} title="Videolink entfernen?">
  <p>Der Videolink wird entfernt. Bestehende Einladungen führen dann in einen leeren Raum.</p>
  <div class="actions gap">
    <button type="button" class="btn danger" class:busy={busy === "remove"} disabled={!!busy} onclick={removeLink}>Entfernen</button>
    <button type="button" class="btn secondary" onclick={() => (removeOpen = false)}>Abbrechen</button>
  </div>
</Dialog>

<style>
  .copy-fallback { margin-top: 10px; display: flex; flex-direction: column; gap: 6px; }
  .copy-fallback code { word-break: break-all; }
</style>
