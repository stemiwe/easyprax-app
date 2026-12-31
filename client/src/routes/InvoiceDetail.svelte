<script lang="ts">
  import type { Client, Commands, Invoice, MailPreview, Reminder, Session } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { demo } from "../lib/env";
  import { addDays, euro, formatDate, formatDateTime, formatMoney, parseMoney, today } from "../lib/format";
  import { downloadPdf, printPdf } from "../lib/pdf";
  import { go, href } from "../lib/router.svelte";
  import { app, core, errorCode, errorText, list, load, remove, term, toast } from "../lib/state.svelte";
  import { INVOICE_KINDS, PAYMENT_METHODS } from "../lib/texts";
  import { deleteDraft } from "../lib/draft-delete";
  import Dialog from "../lib/components/Dialog.svelte";
  import Icon from "../lib/components/Icon.svelte";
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
  let relatedInvoice = $state<Invoice | null>(null);
  let reminders = $state<Reminder[]>([]);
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

  // Storno dialog
  let cancelOpen = $state(false);
  let cancelReason = $state("");

  // Reminder create dialog, PDF preview dialog & mail send preview dialog
  let remOpen = $state(false);
  let remFee = $state("0,00");
  let remDueOn = $state("");
  let remBody = $state("");
  let remError = $state("");
  let remPdfOpen = $state(false);
  let remPdfId = $state("");
  let remPdfTitle = $state("Zahlungserinnerung");
  let remPdfData = $state("");
  let remPdfFilename = $state("Zahlungserinnerung.pdf");
  let remSendOpen = $state(false);
  let remSendTarget = $state<Reminder | null>(null);
  let remMailPreview = $state<MailPreview | null>(null);
  let remMailSubject = $state("");
  let remMailBody = $state("");
  let remShowPassword = $state(false);

  const REMINDER_TITLES: Record<number, string> = {
    1: "Zahlungserinnerung",
    2: "1. Mahnung",
    3: "2. Mahnung",
  };
  const REMINDER_DEFAULT_BODIES: Record<number, string> = {
    1: "bei der Durchsicht meiner Buchhaltung ist mir aufgefallen, dass die unten angeführte Rechnung noch offen ist. Sollte sich Ihre Überweisung mit diesem Schreiben gekreuzt haben, betrachten Sie diese Erinnerung bitte als gegenstandslos.",
    2: "leider konnte ich bislang keinen Zahlungseingang für die unten angeführte Rechnung feststellen. Ich ersuche Sie höflich, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.",
    3: "trotz meiner bisherigen Erinnerungen ist die unten angeführte Rechnung weiterhin unbeglichen. Ich ersuche Sie dringend, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.",
  };

  const formatVat = (tenths: number): string => {
    const t = Math.max(0, Math.round(tenths || 0));
    return t % 10 === 0 ? String(t / 10) : (t / 10).toFixed(1).replace(".", ",");
  };

  async function reload(targetId: string = id): Promise<void> {
    const i = await load("invoice", targetId);
    if (targetId !== id) return;
    if (i.anonymized) { invoice = i; relatedInvoice = null; reminders = []; client = null; pdf = ""; return; } // no person, no PDF any more
    const relatedId = i.cancels_id || i.cancelled_by || null;
    const [c, s, p, rel, remList] = await Promise.all([
      load("client", i.client_id),
      i.session_id ? load("session", i.session_id) : null,
      core("invoice_pdf", { id: targetId }),
      relatedId ? load("invoice", relatedId).catch(() => null) : null,
      i.locked ? list("reminder", { client_id: i.client_id }).catch(() => [] as Reminder[]) : Promise.resolve([] as Reminder[]),
    ]);
    if (targetId !== id) return;
    invoice = i; client = c; session = s; pdf = p.pdf; filename = p.filename;
    relatedInvoice = rel;
    reminders = remList.filter((r) => r.invoice_id === targetId).sort((a, b) => a.level - b.level);
    paidOn = i.last_paid_on ?? today();
  }

  $effect(() => {
    const currentId = id;
    loading = true;
    error = "";
    reload(currentId).catch((e) => (error = errorText(e))).finally(() => { if (currentId === id) loading = false; });
  });

  /** Runs one action; whatever happens, the invoice is read again (a failed send may still have finalised it). */
  async function act(name: string, fn: () => Promise<unknown>, done = "", redirect = ""): Promise<void> {
    if (busy) return;
    busy = name; error = "";
    let ok = false;
    try {
      await fn();
      ok = true;
      if (done) toast(done);
    } catch (e) {
      error = errorText(e);
    }
    if (ok && redirect) {
      busy = "";
      go(redirect);
      return;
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
    const wasLocked = !!invoice?.locked;
    const again = !!invoice?.sent_at;
    return act("send", () => core("invoice_send", { id, again, subject: mailSubject, body: mailBody }), "Die Rechnung wurde verschickt.", wasLocked ? "" : "/rechnungen");
  };

  /** "Als Mail öffnen": the user's own mail program gets the mail with the encrypted PDF attached. */
  async function openMail(): Promise<void> {
    if (!invoice || busy) return;
    if (!(await askAgain("im Mailprogramm öffnen"))) return;
    const wasLocked = !!invoice.locked;
    if (!wasLocked && !(await ask("Die Rechnung wird abgeschlossen und im Mailprogramm geöffnet, wo sie sich vor dem Senden noch bearbeiten lässt. Danach lässt sie sich hier nicht mehr ändern.", "Als Mail öffnen"))) return;
    await act("mail", async () => {
      await core("invoice_mail_open", { id, again: !!invoice?.sent_at });
      if (demo) toast("Demo: Im Browser gibt es kein Mailprogramm; die Rechnung gilt als verschickt.");
      else toast("Die Mail ist im Mailprogramm geöffnet, mit dem verschlüsselten PDF im Anhang. Bitte dort Absender prüfen und senden.", "ok", 9000);
    }, "", wasLocked ? "" : "/rechnungen");
  }

  async function finalize(): Promise<void> {
    if (await ask("Rechnung ohne E-Mail abschließen? Sie bekommt damit ihre Nummer; bearbeiten lässt sie sich dann nur noch, solange sie nicht verschickt ist.", "Abschließen")) {
      await act("finalize", () => core("invoice_finalize", { id }), "Die Rechnung ist abgeschlossen.", "/rechnungen");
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

  function openCancel(): void {
    cancelReason = "";
    cancelOpen = true;
  }

  async function confirmCancel(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    cancelOpen = false;
    busy = "cancel"; error = "";
    try {
      const storno = await core("invoice_cancel", { id, reason: cancelReason.trim() || undefined });
      toast(`Stornorechnung ${storno.number} erstellt.`);
      go(`/rechnungen/${storno.id}`);
    } catch (e) {
      error = errorText(e);
      await reload().catch(() => {});
    } finally {
      busy = "";
    }
  }

  const nextReminderLevel = $derived(reminders.reduce((m, r) => Math.max(m, r.level), 0) + 1);

  function openReminderCreate(): void {
    const level = Math.min(3, nextReminderLevel);
    const configured = level === 1 ? app.practice?.reminder_text_1
      : level === 2 ? app.practice?.reminder_text_2
      : app.practice?.reminder_text_3;
    remFee = formatMoney(app.practice?.reminder_fee ?? "0.00");
    remDueOn = addDays(today(), app.practice?.reminder_term_days ?? 14);
    remBody = (configured && configured.trim()) || REMINDER_DEFAULT_BODIES[level] || REMINDER_DEFAULT_BODIES[3];
    remError = "";
    remOpen = true;
  }

  async function createReminder(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const fee = parseMoney(remFee || "0");
    if (fee === null || fee.startsWith("-")) { remError = "Mahngebühr: bitte einen Betrag ab 0,00 € eingeben."; return; }
    if (!remDueOn) { remError = "Bitte ein Fälligkeitsdatum eingeben."; return; }
    const label = REMINDER_TITLES[Math.min(3, nextReminderLevel)] ?? "Zahlungserinnerung";
    remError = "";
    remOpen = false;
    await act("rem-create", () => core("reminder_create", {
      invoice_id: id,
      fee,
      due_on: remDueOn,
      body: remBody.trim() || null,
    }), `${label} erstellt.`);
  }

  async function openReminderPdf(r: Reminder): Promise<void> {
    if (busy) return;
    busy = `rem-pdf-${r.id}`; error = "";
    try {
      const res = await core("reminder_pdf", { id: r.id });
      remPdfId = r.id;
      remPdfTitle = r.title || REMINDER_TITLES[r.level] || `Stufe ${r.level}`;
      remPdfData = res.pdf;
      remPdfFilename = res.filename;
      remPdfOpen = true;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function exportReminderPdf(): Promise<void> {
    if (!remPdfId || busy) return;
    busy = "rem-export"; error = "";
    try {
      if (demo) {
        await core("reminder_export", { id: remPdfId, filename: remPdfFilename });
        downloadPdf(remPdfData, remPdfFilename);
        toast("Demo: Das PDF wird als Download angeboten.");
      } else {
        const args: Commands["reminder_export"]["args"] & { path?: string } = { id: remPdfId, filename: remPdfFilename };
        if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${remPdfFilename}`;
        await core("reminder_export", args);
        toast("PDF gespeichert.");
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function printReminderPdf(): Promise<void> {
    if (busy || !remPdfData) return;
    busy = "rem-print";
    try { await printPdf(remPdfData); } catch { error = "Das Drucken hat nicht geklappt."; } finally { busy = ""; }
  }

  async function openReminderSend(r: Reminder): Promise<void> {
    if (busy) return;
    const label = r.title || REMINDER_TITLES[r.level] || "Zahlungserinnerung";
    if (r.sent_at && !(await ask(`${label} wurde am ${formatDateTime(r.sent_at)} schon verschickt. Noch einmal direkt senden?`, "Erneut senden"))) return;
    busy = `rem-preview-${r.id}`; error = "";
    try {
      remMailPreview = await core("reminder_mail_preview", { id: r.id });
      remSendTarget = r;
      remMailSubject = remMailPreview.subject;
      remMailBody = remMailPreview.body;
      remShowPassword = false;
      remSendOpen = true;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  function confirmReminderSend(): void {
    const r = remSendTarget;
    if (!r) return;
    remSendOpen = false;
    const label = r.title || REMINDER_TITLES[r.level] || "Zahlungserinnerung";
    void act(`rem-send-${r.id}`, () => core("reminder_send", { id: r.id, mode: "smtp", subject: remMailSubject, body: remMailBody }), `${label} verschickt.`);
  }

  async function openReminderMail(r: Reminder): Promise<void> {
    if (busy) return;
    const label = r.title || REMINDER_TITLES[r.level] || "Zahlungserinnerung";
    if (r.sent_at && !(await ask(`${label} wurde am ${formatDateTime(r.sent_at)} schon verschickt. Noch einmal im Mailprogramm öffnen?`, "Erneut öffnen"))) return;
    await act(`rem-mail-${r.id}`, async () => {
      await core("reminder_mail_open", { id: r.id });
      if (demo) toast(`Demo: Im Browser gibt es kein Mailprogramm; ${label} gilt als verschickt.`);
      else toast(`${label} ist im Mailprogramm geöffnet, mit dem verschlüsselten PDF im Anhang.`, "ok", 9000);
    });
  }

  async function deleteReminder(r: Reminder): Promise<void> {
    const label = r.title || REMINDER_TITLES[r.level] || `Stufe ${r.level}`;
    if (busy || !(await ask(`${label} wirklich löschen?`, "Löschen", true))) return;
    await act(`rem-del-${r.id}`, () => remove("reminder", r.id), `${label} gelöscht.`);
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
  {@const isStorno = !!i.cancels_id || i.status === "storno"}
  {@const isCancelled = !!i.cancelled_by || i.status === "storniert"}
  <div class="row"><h1>{isStorno ? "Stornorechnung" : "Rechnung"} {#if i.locked}{i.number}{:else}<span class="provisional">{i.provisional_number}</span> <span class="tag">Entwurf</span>{/if}</h1></div>
  <div class:draftcols={!i.locked}>
  {#if !i.locked}<aside class="draftform"><InvoiceForm {id} embedded onsaved={() => reload()} /></aside>{/if}
  <div class="main">
  <div class="grid">
    {#if i.locked}<div class="card">
      <dl>
        <dt>{term("Klient:in")}</dt><dd><a href={href(`/klienten/${client.id}`)}>{client.full_name}</a></dd>
        <dt>Datum</dt><dd>{formatDate(i.date)}</dd>
        {#if i.cancels_id}
          <dt>Storno zu</dt><dd><a href={href(`/rechnungen/${i.cancels_id}`)}>Rechnung {relatedInvoice?.number ?? i.cancels_id}</a>{#if i.cancel_reason} <span class="muted">({i.cancel_reason})</span>{/if}</dd>
        {/if}
        {#if i.cancelled_by}
          <dt>Storniert durch</dt><dd><a href={href(`/rechnungen/${i.cancelled_by}`)}>Stornorechnung {relatedInvoice?.number ?? i.cancelled_by}</a></dd>
        {/if}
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
        {#if (i.vat_rate ?? 0) > 0}
          <dt>Netto</dt><dd>{euro(i.net)}</dd>
          <dt>USt ({formatVat(i.vat_rate)} %)</dt><dd>{euro(i.vat)}</dd>
          <dt>Brutto</dt><dd><strong>{euro(i.amount)}</strong></dd>
        {:else}
          <dt>Betrag</dt><dd>{euro(i.amount)}</dd>
        {/if}
        <dt>Zahlungsart</dt><dd>{PAYMENT_METHODS[i.payment_method]}</dd>
        {#if !i.cash && !isStorno}<dt>Fällig</dt><dd>{formatDate(i.due_on) || "–"}{#if i.is_overdue} <span class="tag warn">überfällig</span>{/if}</dd>{/if}
        {#if session}<dt>Sitzung</dt><dd><a href={href(`/sitzungen/${session.id}`)}>{session.nr ? `Nr. ${session.nr}, ` : session.kind_key ? `${session.kind_key}, ` : ""}{formatDate(session.date)}</a></dd>{/if}
        {#if i.service == null}<dt>Diagnose angeben</dt><dd>{i.show_diagnosis === "J" ? "angeben" : i.show_diagnosis === "N" ? "nicht angeben" : "wie eingestellt"}</dd>{/if}
        <dt>Bemerkungen</dt><dd>{i.remarks || "–"}</dd>
        <dt>Status</dt><dd>
          {#if i.status === "storno"}
            <span class="tag warn">Storno</span>{#if i.not_sent} <span class="tag warn">nicht verschickt</span>{/if}
          {:else if i.status === "storniert"}
            <span class="tag">Storniert</span>{#if i.not_sent} <span class="tag warn">nicht verschickt</span>{/if}
          {:else}
            <StatusBadge invoice={i} />
          {/if}
        </dd>
        {#if i.locked && !isStorno}
          <dt>Bezahlt</dt><dd>{#if i.cash}{i.payment_method === "K" ? "mit Karte" : "bar"}{:else if i.paid_on}{formatDate(i.paid_on)}{:else}{isCancelled ? "–" : "offen"}{/if}
            {#if !i.cash && !isCancelled}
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
          <div class="acts"><button type="button" class="btn secondary" class:busy={busy === "send" || busy === "preview"} disabled={!!busy || !client.email} onclick={openSend} title="Noch einmal über den E-Mail-Versand von easyPrax (fragt vorher nach)"><Icon name="send" size={16} /> Direkt senden</button>
            <button type="button" class="btn secondary" class:busy={busy === "mail"} disabled={!!busy} onclick={openMail} title="Noch einmal im eigenen Mailprogramm öffnen (fragt vorher nach)"><Icon name="mail" size={16} /> Als Mail öffnen</button></div>
        {:else}
          <h2>Abgeschlossen</h2>
          <p>am {formatDateTime(i.finalized_at)}{#if i.not_sent}; die <strong>E-Mail wurde nicht verschickt</strong>{:else}, ohne E-Mail (zum Drucken){/if}.<br>
            {#if i.edited_at}Zuletzt bearbeitet am {formatDateTime(i.edited_at)}.<br>{/if}
            {#if !i.imported && !isStorno && !isCancelled}<span class="muted">Bis zum Verschicken lässt sich die Rechnung noch bearbeiten; jede Fassung behält ihr PDF.</span>{/if}</p>
          {#if i.not_sent || !i.imported}
            <div class="acts"><button type="button" class="btn" class:busy={busy === "send" || busy === "preview"} disabled={!!busy || !client.email} onclick={openSend}><Icon name="send" size={16} /> {i.not_sent ? "Erneut senden" : "Direkt senden"}</button>
              <button type="button" class="btn secondary" class:busy={busy === "mail"} disabled={!!busy} onclick={openMail}><Icon name="mail" size={16} /> Als Mail öffnen</button></div>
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
          <button type="button" class="btn" class:busy={busy === "send" || busy === "preview"} disabled={!!busy || !client.email} onclick={openSend} title="Über den E-Mail-Versand von easyPrax (Einstellungen → E-Mail)"><Icon name="send" size={16} /> Direkt senden</button>
          <button type="button" class="btn secondary" class:busy={busy === "mail"} disabled={!!busy} onclick={openMail} title="Im eigenen Mailprogramm öffnen und dort vor dem Senden noch bearbeiten"><Icon name="mail" size={16} /> Als Mail öffnen</button>
          <button type="button" class="btn secondary" class:busy={busy === "finalize"} disabled={!!busy} onclick={finalize}><Icon name="check" size={16} /> Ohne E-Mail abschließen</button>
          <button type="button" class="btn secondary" disabled={!!busy} onclick={del}><Icon name="trash" size={16} /> Löschen</button>
        </div>
        {#if !client.email}<p class="muted">Bei dieser Person ist keine E-Mail-Adresse eingetragen: „Direkt senden“ geht nicht; im Mailprogramm lässt sich die Adresse selbst eintragen.</p>{/if}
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

  {#if i.locked && !isStorno && !isCancelled && (i.is_open || reminders.length > 0)}
    <div class="card scroll">
      <div class="row cardhead">
        <h2>Zahlungserinnerungen</h2>
        {#if i.is_open && reminders.length < 3}
          <button type="button" class="btn small" class:busy={busy === "rem-create"} disabled={!!busy} onclick={openReminderCreate}>{REMINDER_TITLES[Math.min(3, nextReminderLevel)] ?? "Zahlungserinnerung"} erstellen</button>
        {/if}
      </div>
      {#if reminders.length}
        <table class="reflow">
          <thead><tr>
            <th>Stufe</th>
            <th class="num">Datum</th>
            <th class="num">Fällig am</th>
            <th class="num">Mahngebühr</th>
            <th class="num">Gesamt</th>
            <th>Status</th>
            <th class="rowacts">Aktionen</th>
          </tr></thead>
          <tbody>
            {#each reminders as r (r.id)}
              <tr>
                <td data-label="Stufe">{r.title || REMINDER_TITLES[r.level] || `Stufe ${r.level}`}</td>
                <td class="num" data-label="Datum">{formatDate(r.date)}</td>
                <td class="num" data-label="Fällig am">{formatDate(r.due_on)}</td>
                <td class="num" data-label="Mahngebühr">{euro(r.fee)}</td>
                <td class="num" data-label="Gesamt">{euro(r.total)}</td>
                <td data-label="Status">
                  {#if r.sent_at}<span class="tag ok">verschickt {formatDateTime(r.sent_at)}</span>
                  {:else}<span class="tag">nicht verschickt</span>{/if}
                </td>
                <td class="rowacts" data-label="Aktionen">
                  <span class="acts rem-acts">
                    <button type="button" class="btn small secondary" class:busy={busy === `rem-pdf-${r.id}`} disabled={!!busy} onclick={() => openReminderPdf(r)}>PDF</button>
                    <button type="button" class="btn small secondary" class:busy={busy === `rem-send-${r.id}` || busy === `rem-preview-${r.id}`} disabled={!!busy || !client.email} onclick={() => openReminderSend(r)}>Direkt senden</button>
                    <button type="button" class="btn small secondary" class:busy={busy === `rem-mail-${r.id}`} disabled={!!busy} onclick={() => openReminderMail(r)}>Als Mail öffnen</button>
                    {#if !r.sent_at}
                      <button type="button" class="act" disabled={!!busy} title="Löschen" aria-label="{r.title || `Stufe ${r.level}`} löschen" onclick={() => deleteReminder(r)}><Icon name="trash" /></button>
                    {/if}
                  </span>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <p class="muted">Noch keine Zahlungserinnerung erstellt. Es sind bis zu 3 Stufen möglich (Zahlungserinnerung, 1. Mahnung, 2. Mahnung).</p>
      {/if}
    </div>
  {/if}

  <h2>{i.locked ? "PDF" : "Vorschau"}</h2>
  {#if pdf}<PdfViewer data={pdf} />{/if}
  </div>
  </div>
  <div class="actions pagebar">
    {#if session}<a class="btn secondary" href={href(`/sitzungen/${session.id}`)}><Icon name="sessions" size={16} /> Zur Sitzung</a>{/if}
    <button type="button" class="btn secondary" class:busy={busy === "print"} disabled={!!busy || !pdf} onclick={print}><Icon name="print" size={16} /> Drucken</button>
    {#if i.locked}<button type="button" class="btn secondary" class:busy={busy === "export"} disabled={!!busy} onclick={() => (saveOpen = true)}><Icon name="download" size={16} /> PDF speichern unter …</button>{/if}
    {#if i.locked && !i.imported && !i.sent_at && !isStorno && !isCancelled}<button type="button" class="btn secondary" disabled={!!busy} onclick={edit}><Icon name="edit" size={16} /> Bearbeiten</button>{/if}
    {#if i.imported && !isStorno && !isCancelled}<a class="btn secondary" href={href(`/rechnungen/${id}/bearbeiten`)}><Icon name="edit" size={16} /> Bearbeiten</a>{/if}
    {#if i.locked && !isStorno && !isCancelled}<button type="button" class="btn secondary" class:busy={busy === "cancel"} disabled={!!busy} onclick={openCancel}><Icon name="ban" size={16} /> Stornieren / Gutschrift</button>{/if}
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

  <Dialog bind:open={cancelOpen} title="Rechnung stornieren / Gutschrift erstellen">
    <form onsubmit={confirmCancel}>
      <ul class="explain">
        <li>Erstellt eine abgeschlossene Stornorechnung mit negativer Summe und der nächsten fortlaufenden Nummer.</li>
        <li>Die ursprüngliche Rechnung {i.number} bleibt als „Storniert“ unverändert erhalten (§ 131 BAO).</li>
        <li>Dieser Vorgang lässt sich nicht rückgängig machen.</li>
      </ul>
      <div class="field">
        <label for="cancel-reason">Stornogrund (optional)</label>
        <input id="cancel-reason" type="text" bind:value={cancelReason} maxlength="500" autocomplete="off" placeholder="z. B. Korrektur Betrag oder Datum">
      </div>
      <div class="actions">
        <button class="btn danger" class:busy={busy === "cancel"} disabled={!!busy}>Stornieren / Gutschrift erstellen</button>
        <button type="button" class="btn secondary" onclick={() => (cancelOpen = false)}>Abbrechen</button>
      </div>
    </form>
  </Dialog>

  <Dialog bind:open={remOpen} title="{REMINDER_TITLES[Math.min(3, nextReminderLevel)] ?? 'Zahlungserinnerung'} erstellen">
    <form onsubmit={createReminder}>
      {#if remError}<p class="msg error" role="alert">{remError}</p>{/if}
      <p class="muted">Stufe {Math.min(3, nextReminderLevel)} von 3 für Rechnung {i.number} ({euro(i.amount)}).</p>
      <div class="inline-fields">
        <div class="field">
          <label for="rem-due">Neue Zahlungsfrist</label>
          <input id="rem-due" type="date" bind:value={remDueOn} required>
        </div>
        <div class="field">
          <label for="rem-fee">Mahngebühr (€)</label>
          <input id="rem-fee" class="num" type="text" inputmode="decimal" bind:value={remFee} autocomplete="off"
            onblur={() => { const m = parseMoney(remFee || "0"); if (m) remFee = formatMoney(m); }}>
        </div>
      </div>
      <div class="field">
        <label for="rem-body">Text im PDF</label>
        <textarea id="rem-body" rows="6" bind:value={remBody} maxlength="10000"></textarea>
        <small class="fhelp">Die Anrede wird automatisch vorangestellt; Rechnungsdaten und Bankverbindung erscheinen darunter.</small>
      </div>
      <div class="actions">
        <button class="btn" class:busy={busy === "rem-create"} disabled={!!busy || !remDueOn}>{REMINDER_TITLES[Math.min(3, nextReminderLevel)] ?? "Zahlungserinnerung"} erstellen</button>
        <button type="button" class="btn secondary" onclick={() => (remOpen = false)}>Abbrechen</button>
      </div>
    </form>
  </Dialog>

  <Dialog bind:open={remSendOpen} title="{remSendTarget?.title || REMINDER_TITLES[remSendTarget?.level ?? 1] || 'Zahlungserinnerung'} senden">
    {#if remMailPreview}
      <p><strong>An:</strong> {remMailPreview.to || "– keine Adresse –"}</p>
      <div class="field"><label for="rem-mail-subject">Betreff</label><input id="rem-mail-subject" type="text" bind:value={remMailSubject} maxlength="300"></div>
      <div class="field"><label for="rem-mail-body">Text</label><textarea id="rem-mail-body" rows="10" bind:value={remMailBody}></textarea></div>
      <p class="muted">Änderungen gelten nur für diese Mail; die E-Mail-Vorlage bleibt unverändert.</p>
      <p class="muted">Anhang: {remMailPreview.attachment} ({remMailPreview.uses_invoice_pdf ? "Originalrechnung" : "Zahlungserinnerung"}, {term("geschützt mit dem Passwort der Klientin / des Klienten.")})</p>
      <p class="muted">Rechnungs-Passwort:
        {#if remShowPassword}<code class="secret">{client.invoice_password}</code> <button type="button" class="btn small secondary" onclick={() => (remShowPassword = false)}>Verbergen</button>
        {:else}<button type="button" class="btn small secondary" onclick={() => (remShowPassword = true)}>Anzeigen</button>{/if}</p>
      <div class="actions">
        <button type="button" class="btn" disabled={!remMailPreview.to || !remMailSubject.trim()} onclick={confirmReminderSend}>Jetzt verschicken</button>
        <button type="button" class="btn secondary" onclick={() => (remSendOpen = false)}>Abbrechen</button>
      </div>
    {/if}
  </Dialog>

  <Dialog bind:open={remPdfOpen} title={remPdfTitle} big>
    <div class="acts rem-pdf-bar">
      <button type="button" class="btn secondary" class:busy={busy === "rem-print"} disabled={!!busy || !remPdfData} onclick={printReminderPdf}>Drucken</button>
      <button type="button" class="btn secondary" class:busy={busy === "rem-export"} disabled={!!busy} onclick={exportReminderPdf}>PDF speichern unter …</button>
      <button type="button" class="btn" onclick={() => (remPdfOpen = false)}>Schließen</button>
    </div>
    {#if remPdfData}<PdfViewer data={remPdfData} />{/if}
  </Dialog>
{/if}

<style>
  .lines { white-space: pre-line; }
  /* Draft: fields in a column on the left, preview on the right (Stefan 2026-12-08). */
  .draftcols { display: grid; grid-template-columns: minmax(340px, 440px) minmax(0, 1fr); gap: 16px; align-items: start; }
  .draftcols > * { min-width: 0; }
  @media (max-width: 1000px) { .draftcols { grid-template-columns: minmax(0, 1fr); } }
  .rem-acts { justify-content: flex-end; }
  .rem-pdf-bar { margin-bottom: 12px; }
</style>
