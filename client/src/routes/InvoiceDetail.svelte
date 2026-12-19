<script lang="ts">
  import type { Client, Commands, Invoice, MailPreview, Session } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { demo } from "../lib/env";
  import { euro, formatDate, formatDateTime, today } from "../lib/format";
  import { downloadPdf, printPdf } from "../lib/pdf";
  import { go, href } from "../lib/router.svelte";
  import { core, errorCode, errorText, load, term, toast } from "../lib/state.svelte";
  import { INVOICE_KINDS, PAYMENT_METHODS } from "../lib/texts";
  import { deleteDraft } from "../lib/draft-delete";
  import Dialog from "../lib/components/Dialog.svelte";
  import InvoiceForm from "./InvoiceForm.svelte";
  import AnonymousInvoice from "../lib/components/AnonymousInvoice.svelte";
  import InvoiceVersions from "../lib/components/InvoiceVersions.svelte";
  import PdfViewer from "../lib/components/PdfViewer.svelte";
  import StatusBadge from "../lib/components/StatusBadge.svelte";
  import { formatUnits } from "../lib/units";

  let { id }: { id: string } = $props();

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let invoice = $state<Invoice | null>(null);
  let client = $state<Client | null>(null);
  let session = $state<Session | null>(null);
  let pdf = $state("");
  let filename = $state("Rechnung.pdf");
  let paidOn = $state(today());
  let preview = $state<MailPreview | null>(null);
  let mailSubject = $state("");
  let mailBody = $state("");
  let sendOpen = $state(false);
  let showPassword = $state(false);   // the client's invoice password in the send dialog (Stefan 2026-12-14)
  let saveOpen = $state(false);
  let encrypted = $state(true);

  async function reload(): Promise<void> {
    const i = await load("invoice", id);
    if (i.anonymized) { invoice = i; client = null; pdf = ""; return; } // no person, no PDF any more
    const [c, s, p] = await Promise.all([load("client", i.client_id), i.session_id ? load("session", i.session_id) : null, core("invoice_pdf", { id })]);
    invoice = i; client = c; session = s; pdf = p.pdf; filename = p.filename;
    paidOn = i.last_paid_on ?? today();
  }
  reload().catch((e) => (error = errorText(e))).finally(() => (loading = false));

  /** Runs one action; whatever happens, the invoice is read again (a failed send may still have finalised it). */
  async function act(name: string, fn: () => Promise<unknown>, done = ""): Promise<void> {
    if (busy) return;
    busy = name; error = "";
    try {
      await fn();
      if (done) toast(done);
    } catch (e) {
      error = errorText(e);
    }
    try { await reload(); } catch (e) { error ||= errorText(e); }
    busy = "";
  }

  /** Already sent once (mail or mail program): only after a yes it goes out again (`again`). */
  const askAgain = async (how: string) => !invoice?.sent_at || await ask(
    `Diese Rechnung wurde am ${formatDateTime(invoice.sent_at)} schon an ${invoice.sent_to || "die Klientin / den Klienten"} verschickt. Noch einmal ${how}?`, "Erneut senden");

  async function openSend(): Promise<void> {
    if (busy || !(await askAgain("direkt senden"))) return;
    busy = "preview"; error = "";
    try {
      preview = await core("invoice_mail_preview", { id });
      mailSubject = preview.subject; mailBody = preview.body;
      showPassword = false;
      sendOpen = true;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
  // The text as edited in the dialog goes out (this mail only; the template stays as it is).
  const send = () => {
    sendOpen = false;
    const again = !!invoice?.sent_at;
    return act("send", () => core("invoice_send", { id, again, subject: mailSubject, body: mailBody }), "Die Rechnung wurde verschickt.");
  };

  /** "Als Mail öffnen": the user's own mail program gets the mail with the encrypted PDF attached. */
  async function openMail(): Promise<void> {
    if (!invoice || busy) return;
    if (!(await askAgain("im Mailprogramm öffnen"))) return;
    if (!invoice.locked && !(await ask("Die Rechnung wird abgeschlossen und im Mailprogramm geöffnet, wo sie sich vor dem Senden noch bearbeiten lässt. Danach lässt sie sich hier nicht mehr ändern.", "Als Mail öffnen"))) return;
    await act("mail", async () => {
      await core("invoice_mail_open", { id, again: !!invoice?.sent_at });
      if (demo) toast("Demo: Im Browser gibt es kein Mailprogramm; die Rechnung gilt als verschickt.");
      else toast("Die Mail ist im Mailprogramm geöffnet, mit dem verschlüsselten PDF im Anhang. Bitte dort Absender prüfen und senden.", "ok", 9000);
    });
  }

  async function finalize(): Promise<void> {
    if (await ask("Rechnung ohne E-Mail abschließen? Sie bekommt damit ihre Nummer; bearbeiten lässt sie sich dann nur noch, solange sie nicht verschickt ist.", "Abschließen")) {
      await act("finalize", () => core("invoice_finalize", { id }), "Die Rechnung ist abgeschlossen.");
    }
  }

  async function del(): Promise<void> {
    if (!(await ask("Diesen Entwurf wirklich löschen?", "Löschen", true))) return;
    busy = "delete"; error = "";
    try {
      await deleteDraft({ id, session_id: invoice?.session_id ?? null });
      go("/rechnungen/entwuerfe");
    } catch (e) {
      error = errorText(e);
      busy = "";
    }
  }

  /** A final invoice can be edited until it is sent: the rules first, then the form (which makes a new version). */
  async function edit(): Promise<void> {
    if (await ask("Abgeschlossene Rechnung bearbeiten?", "Bearbeiten", false, [
      "Nicht erlaubt, wenn die Rechnung schon verschickt oder übergeben wurde.",
      "Ausgedruckte oder gespeicherte Exemplare bitte vernichten.",
      "Die Nummer bleibt, es entsteht ein neues PDF.",
      "Das bisherige PDF bleibt als „Frühere Fassung“ erhalten.",
    ])) go(`/rechnungen/${id}/bearbeiten`);
  }

  async function saveAs(): Promise<void> {
    saveOpen = false;
    if (busy) return;
    busy = "export"; error = "";
    try {
      if (demo) {
        // Browser with the mock core: no file system, so the preview PDF is offered as a download.
        await core("invoice_export", { id, filename, encrypted });
        downloadPdf(pdf, filename);
        toast("Demo: Das PDF wird als Download angeboten, immer unverschlüsselt.");
      } else {
        // In the app the shell opens the save dialog itself; the UI never sees or passes a path.
        const args: Commands["invoice_export"]["args"] & { path?: string } = { id, filename, encrypted };
        // Development only (smoke:core through easyprax-bridge, which has no dialog): the file goes into the run's tmp dir.
        if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${encrypted ? "verschluesselt-" : ""}${filename}`;
        await core("invoice_export", args);
        toast(encrypted ? "PDF gespeichert (mit dem Rechnungs-Passwort geschützt)." : "PDF gespeichert (unverschlüsselt).");
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e); // "cancelled": the user closed the save dialog
    } finally {
      busy = "";
    }
  }

  async function print(): Promise<void> {
    if (busy || !pdf) return;
    busy = "print";
    try { await printPdf(pdf); } catch { error = "Das Drucken hat nicht geklappt."; } finally { busy = ""; }
  }
</script>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else if invoice?.anonymized}<AnonymousInvoice {invoice} />
{:else if invoice && client}
  {@const i = invoice}
  <div class="row"><h1>Rechnung {#if i.locked}{i.number}{:else}<span class="provisional">{i.provisional_number}</span> <span class="tag">Entwurf</span>{/if}</h1>
    <span class="acts">
      {#if session}<a class="btn secondary" href={href(`/sitzungen/${session.id}`)}>Zur Sitzung</a>{/if}
      <button type="button" class="btn secondary" class:busy={busy === "print"} disabled={!!busy || !pdf} onclick={print}>Drucken</button>
      {#if i.locked}<button type="button" class="btn secondary" class:busy={busy === "export"} disabled={!!busy} onclick={() => (saveOpen = true)}>PDF speichern unter …</button>{/if}
      {#if i.locked && !i.imported && !i.sent_at}<button type="button" class="btn secondary" disabled={!!busy} onclick={edit}>Bearbeiten</button>{/if}
      {#if i.imported}<a class="btn secondary" href={href(`/rechnungen/${id}/bearbeiten`)}>Bearbeiten</a>{/if}
    </span></div>
  <div class:draftcols={!i.locked}>
  {#if !i.locked}<aside class="draftform"><InvoiceForm {id} embedded onsaved={reload} /></aside>{/if}
  <div class="main">
  <div class="grid">
    {#if i.locked}<div class="card">
      <dl>
        <dt>{term("Klient:in")}</dt><dd><a href={href(`/klienten/${client.id}`)}>{client.full_name}</a></dd>
        <dt>Datum</dt><dd>{formatDate(i.date)}</dd>
        {#if i.service != null}
          <!-- since 0.2.2: the invoice's own text, never the session kind's -->
          <dt>Dienstleistung</dt><dd><span class="lines">{i.service || INVOICE_KINDS[i.kind]}</span>{#if i.kind === "T"}, {formatUnits(i.units)} Einheit(en){/if}
            {#if i.kind !== "T"}<span class="muted">(abgerechnet als {INVOICE_KINDS[i.kind]})</span>{/if}</dd>
          {#if i.extra_text}<dt>Zusatztext</dt><dd><span class="lines">{i.extra_text}</span></dd>{/if}
          <dt>Angegeben</dt><dd>{[i.print_diagnosis && "Diagnose", i.print_svnr && "SVNR", i.print_address && "Adresse"].filter(Boolean).join(", ") || "–"}</dd>
        {:else}
          <dt>Dienstleistung</dt><dd>{i.session_kind_label || INVOICE_KINDS[i.kind]}{#if i.kind === "T"}, {formatUnits(i.units)} Einheit(en){/if}
            {#if i.session_kind_label && i.session_kind_label !== INVOICE_KINDS[i.kind]}<span class="muted">(abgerechnet als {INVOICE_KINDS[i.kind]})</span>{/if}</dd>
        {/if}
        <dt>Betrag</dt><dd>{euro(i.amount)}</dd>
        <dt>Zahlungsart</dt><dd>{PAYMENT_METHODS[i.payment_method]}</dd>
        {#if !i.cash}<dt>Fällig</dt><dd>{formatDate(i.due_on) || "–"}{#if i.is_overdue} <span class="tag warn">überfällig</span>{/if}</dd>{/if}
        {#if session}<dt>Sitzung</dt><dd><a href={href(`/sitzungen/${session.id}`)}>{session.nr ? `Nr. ${session.nr}, ` : ""}{formatDate(session.date)}</a></dd>{/if}
        {#if i.service == null}<dt>Diagnose angeben</dt><dd>{i.show_diagnosis === "J" ? "angeben" : i.show_diagnosis === "N" ? "nicht angeben" : "wie eingestellt"}</dd>{/if}
        <dt>Bemerkungen</dt><dd>{i.remarks || "–"}</dd>
        <dt>Status</dt><dd><StatusBadge invoice={i} /></dd>
        {#if i.locked}
          <dt>Bezahlt</dt><dd>{#if i.cash}{i.payment_method === "K" ? "mit Karte" : "bar"}{:else if i.paid_on}{formatDate(i.paid_on)}{:else}offen{/if}
            {#if !i.cash}
              <form class="paid-form" onsubmit={(e) => { e.preventDefault(); void act("paid", () => core("invoice_set_paid", { id, paid_on: i.paid_on ? null : paidOn }), i.paid_on ? "Zurück auf offen gesetzt." : "Als bezahlt markiert."); }}>
                {#if i.paid_on}<button class="btn small secondary" disabled={!!busy}>Zurück auf offen</button>
                {:else}<input type="date" bind:value={paidOn} max={today()} required aria-label="Bezahlt am">
                  <button class="btn small" disabled={!!busy || !paidOn}>Als bezahlt markieren</button>{/if}
              </form>
            {/if}</dd>
        {/if}
      </dl>
    </div>{/if}
    <div class="card">
      {#if i.locked}
        {#if i.sent_at && i.sent_to}
          <h2>Verschickt</h2>
          <p>am {formatDateTime(i.sent_at)} an {i.sent_to}.<br><span class="muted">Die Rechnung ist damit abgeschlossen; nur „bezahlt“ lässt sich noch ändern.</span></p>
          <div class="acts"><button type="button" class="btn secondary" class:busy={busy === "send" || busy === "preview"} disabled={!!busy || !client.email} onclick={openSend} title="Noch einmal über den E-Mail-Versand von easyPrax (fragt vorher nach)">Direkt senden</button>
            <button type="button" class="btn secondary" class:busy={busy === "mail"} disabled={!!busy} onclick={openMail} title="Noch einmal im eigenen Mailprogramm öffnen (fragt vorher nach)">Als Mail öffnen</button></div>
        {:else}
          <h2>Abgeschlossen</h2>
          <p>am {formatDateTime(i.finalized_at)}{#if i.not_sent}; die <strong>E-Mail wurde nicht verschickt</strong>{:else}, ohne E-Mail (zum Drucken){/if}.<br>
            {#if i.edited_at}Zuletzt bearbeitet am {formatDateTime(i.edited_at)}.<br>{/if}
            {#if !i.imported}<span class="muted">Bis zum Verschicken lässt sich die Rechnung noch bearbeiten; jede Fassung behält ihr PDF.</span>{/if}</p>
          {#if i.not_sent || !i.imported}
            <div class="acts"><button type="button" class="btn" class:busy={busy === "send" || busy === "preview"} disabled={!!busy || !client.email} onclick={openSend}>{i.not_sent ? "Erneut senden" : "Direkt senden"}</button>
              <button type="button" class="btn secondary" class:busy={busy === "mail"} disabled={!!busy} onclick={openMail}>Als Mail öffnen</button></div>
          {/if}
        {/if}
        {#if i.imported}<p class="muted">Importiert: Diese Rechnung kam aus einem Datenimport und hat kein gespeichertes PDF; sie lässt sich weiter bearbeiten, ihre Nummer bleibt.</p>
        {:else if i.sent_at}<p class="muted">Gesperrt: Eine verschickte Rechnung bleibt unverändert erhalten, mit ihrem gespeicherten PDF.</p>{/if}
        {#if i.versions?.length}<InvoiceVersions versions={i.versions} number={i.number} />{/if}
      {:else}
        <h2>Entwurf</h2>
        <p>Die Vorschau zeigt die Rechnung, wie sie verschickt wird; die Felder links sind direkt änderbar. Die Nummer <span class="provisional">{i.provisional_number}</span> ist vorläufig und wird beim Abschließen vergeben.</p>
        <p><strong>An:</strong> {client.email || "– keine Adresse –"}</p>
        <div class="acts">
          <button type="button" class="btn" class:busy={busy === "send" || busy === "preview"} disabled={!!busy || !client.email} onclick={openSend} title="Über den E-Mail-Versand von easyPrax (Einstellungen → E-Mail)">Direkt senden</button>
          <button type="button" class="btn secondary" class:busy={busy === "mail"} disabled={!!busy} onclick={openMail} title="Im eigenen Mailprogramm öffnen und dort vor dem Senden noch bearbeiten">Als Mail öffnen</button>
          <button type="button" class="btn secondary" class:busy={busy === "finalize"} disabled={!!busy} onclick={finalize}>Ohne E-Mail abschließen</button>
          <button type="button" class="btn secondary" disabled={!!busy} onclick={del}>Löschen</button>
        </div>
        {#if !client.email}<p class="muted">In der Akte ist keine E-Mail-Adresse eingetragen: „Direkt senden“ geht nicht; im Mailprogramm lässt sich die Adresse selbst eintragen.</p>{/if}
        <ul class="explain">
          <li>„Direkt senden“ zeigt Betreff und Text vorher an; beides lässt sich für diese Mail ändern.</li>
          <li>„Als Mail öffnen“ schließt die Rechnung ab und öffnet das Mailprogramm mit Empfänger, Betreff, Text und dem verschlüsselten PDF im Anhang.</li>
          <li>Es bleibt keine Kopie des PDFs in „Downloads“ liegen.</li>
          <li>Thunderbird: Absender = Absender-Adresse aus Einstellungen → E-Mail.</li>
          <li>Outlook, KMail, Evolution: Absender im Mailprogramm selbst prüfen.</li>
        </ul>
      {/if}
    </div>
  </div>
  <h2>{i.locked ? "PDF" : "Vorschau"}</h2>
  {#if pdf}<PdfViewer data={pdf} />{/if}
  </div>
  </div>

  <Dialog bind:open={sendOpen} title={i.locked ? "Rechnung erneut senden" : "Rechnung senden"}>
    {#if preview}
      <p><strong>An:</strong> {preview.to || "– keine Adresse –"}</p>
      <div class="field"><label for="mail-subject">Betreff</label><input id="mail-subject" type="text" bind:value={mailSubject} maxlength="300"></div>
      <div class="field"><label for="mail-body">Text</label><textarea id="mail-body" rows="12" bind:value={mailBody}></textarea></div>
      <p class="muted">Änderungen gelten nur für diese Mail; die Vorlage bleibt, wie sie ist.</p>
      <p class="muted">Anhang: {preview.attachment}, {term("geschützt mit dem Passwort der Klientin / des Klienten.")}</p>
      <p class="muted">Rechnungs-Passwort:
        {#if showPassword}<code class="secret">{client.invoice_password}</code> <button type="button" class="btn small secondary" onclick={() => (showPassword = false)}>Verbergen</button>
        {:else}<button type="button" class="btn small secondary" onclick={() => (showPassword = true)}>Anzeigen</button>{/if}</p>
      {#if !i.locked}<p class="muted">Mit dem Verschicken wird die Rechnung abgeschlossen und lässt sich nicht mehr ändern.</p>{/if}
      <div class="actions">
        <button type="button" class="btn" disabled={!preview.to || !mailSubject.trim()} onclick={send}>Jetzt verschicken</button>
        <button type="button" class="btn secondary" onclick={() => (sendOpen = false)}>Abbrechen</button>
      </div>
    {/if}
  </Dialog>

  <Dialog bind:open={saveOpen} title="PDF speichern unter …">
    <fieldset class="plain">
      <legend>Wie soll das PDF gespeichert werden?</legend>
      <div class="field check"><label><input type="radio" name="enc" checked={encrypted} onchange={() => (encrypted = true)}> verschlüsselt, {term("mit dem Rechnungs-Passwort der Klientin / des Klienten")}</label></div>
      <div class="field check"><label><input type="radio" name="enc" checked={!encrypted} onchange={() => (encrypted = false)}> unverschlüsselt</label></div>
    </fieldset>
    <p class="muted">Die gespeicherte Datei liegt außerhalb von easyPrax und ist dort nicht mehr geschützt als der Ordner, in dem sie liegt.</p>
    <div class="actions">
      <button type="button" class="btn" onclick={saveAs}>Speichern</button>
      <button type="button" class="btn secondary" onclick={() => (saveOpen = false)}>Abbrechen</button>
    </div>
  </Dialog>
{/if}

<style>
  .lines { white-space: pre-line; }
  /* Draft: fields in a column on the left, preview on the right (Stefan 2026-12-08). */
  .draftcols { display: grid; grid-template-columns: minmax(340px, 440px) minmax(0, 1fr); gap: 16px; align-items: start; }
  .draftcols > * { min-width: 0; }
  @media (max-width: 1000px) { .draftcols { grid-template-columns: minmax(0, 1fr); } }
</style>
