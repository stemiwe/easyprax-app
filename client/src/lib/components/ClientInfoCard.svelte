<script lang="ts">
  // "Informationen für Klient:in" in the client record (Stefan 2026-12-08): the text, a PDF preview, and sending it as
  // an AES-encrypted ZIP (password = invoice password) by mail from the app or through the user's mail program.
  import type { Client } from "../api";
  import { ask } from "../confirm.svelte";
  import { demo } from "../env";
  import { core, errorText, toast } from "../state.svelte";
  import Dialog from "./Dialog.svelte";
  import PdfViewer from "./PdfViewer.svelte";

  let { client }: { client: Client } = $props();

  let busy = $state("");
  let error = $state("");
  let preview = $state("");
  let previewOpen = $state(false);

  async function run(what: string, fn: () => Promise<void>): Promise<void> {
    if (busy) return;
    busy = what; error = "";
    try {
      await fn();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  const showPdf = () => run("pdf", async () => {
    preview = (await core("client_info_pdf", { client_id: client.id })).pdf;
    previewOpen = true;
  });

  async function send(): Promise<void> {
    if (!(await ask(`Die Informationen als passwortgeschützte ZIP-Datei an ${client.email} senden? Passwort: das für Rechnungen.`, "Senden"))) return;
    await run("send", async () => {
      const r = await core("client_info_send", { client_id: client.id });
      toast(`Gesendet an ${r.to}.`);
    });
  }

  const mailOpen = () => run("open", async () => {
    await core("client_info_mail_open", { client_id: client.id });
    if (demo) toast("Demo: Im Browser gibt es kein Mailprogramm.");
    else toast("Die Mail ist im Mailprogramm geöffnet, mit der verschlüsselten ZIP-Datei im Anhang. Bitte dort prüfen und senden.", "ok", 9000);
  });
</script>

<div class="card">
  {#if error}<p class="msg error" role="alert">{error}</p>{/if}
  {#if client.client_info.trim()}
    <p class="pre">{client.client_info}</p>
    <div class="actions gap">
      <button type="button" class="btn small" class:busy={busy === "send"} disabled={!!busy || !client.email}
        title={client.email ? "Als passwortgeschützte ZIP-Datei (AES) per E-Mail senden, wie eine Rechnung" : "In der Akte ist keine E-Mail-Adresse eingetragen."} onclick={send}>Per E-Mail senden</button>
      <button type="button" class="btn small secondary" class:busy={busy === "open"} disabled={!!busy} onclick={mailOpen}
        title="Das Mailprogramm öffnen, die verschlüsselte ZIP-Datei im Anhang">Als Mail öffnen</button>
      <button type="button" class="btn small secondary" class:busy={busy === "pdf"} disabled={!!busy} onclick={showPdf}>Als PDF ansehen</button>
    </div>
    <small class="muted">ZIP-Datei mit AES-Verschlüsselung; zum Öffnen braucht es ein Programm wie 7-Zip (die eingebaute ZIP-Funktion von Windows kann das nicht).</small>
  {:else}
    <p class="muted">Noch kein Text: beim Bearbeiten der Akte eintragen.</p>
  {/if}
</div>

<Dialog bind:open={previewOpen} big title="Informationen · Vorschau">
  {#if preview}<PdfViewer data={preview} />{/if}
  <div class="actions gap"><button type="button" class="btn" onclick={() => (previewOpen = false)}>Schließen</button></div>
</Dialog>

<style>
  .pre { white-space: pre-wrap; }
  small { display: block; margin-top: 6px; }
</style>
