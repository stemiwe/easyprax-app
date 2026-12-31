<script lang="ts">
  import type { Appointment, Client, ClientField, Commands, Invoice, MailTemplate, Session, SessionField, SessionKind } from "../lib/api";
  import { euro, formatDate, today } from "../lib/format";
  import { href } from "../lib/router.svelte";
  import { app, core, errorCode, errorText, list, load, term, toast } from "../lib/state.svelte";
  import { GENDERS } from "../lib/texts";
  import { sortRows, type SortState } from "../lib/sort";
  import { kindLabel } from "../lib/kinds";
  import Dialog from "../lib/components/Dialog.svelte";
  import Field from "../lib/components/Field.svelte";
  import PasswordInput from "../lib/components/PasswordInput.svelte";
  import PdfViewer from "../lib/components/PdfViewer.svelte";
  import SessionTable from "../lib/components/SessionTable.svelte";
  import { inTauri } from "../lib/env";
  import Files from "../lib/components/Files.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import InvoiceTable from "../lib/components/InvoiceTable.svelte";
  import ClientInfoCard from "../lib/components/ClientInfoCard.svelte";
  import ClientReports from "../lib/components/ClientReports.svelte";
  import ClientApplications from "../lib/components/ClientApplications.svelte";
  import ClientChronology from "../lib/components/ClientChronology.svelte";
  import DestroyClient from "../lib/components/DestroyClient.svelte";
  import StatementDialog from "../lib/components/StatementDialog.svelte";
  import VideoCard from "../lib/components/VideoCard.svelte";

  type DetailTab = "uebersicht" | "berichte" | "antraege" | "chronologie";
  const DETAIL_TABS: [DetailTab, string][] = [
    ["uebersicht", "Übersicht"],
    ["berichte", "Berichte"],
    ["antraege", "Anträge & Kontingente"],
    ["chronologie", "Chronologie"],
  ];
  const CLIENT_FILE_LABELS = ["Ärztliche Bestätigung", "Befund", "Überweisung", "Antrag", "Einverständniserklärung"];

  let { id }: { id: string } = $props();

  let activeTab = $state<DetailTab>("uebersicht");
  let loading = $state(true);
  let error = $state("");
  let client = $state<Client | null>(null);
  let sessions = $state<Session[]>([]);
  let invoices = $state<Invoice[]>([]);
  let appointments = $state<Appointment[]>([]);
  let kinds = $state<SessionKind[]>([]);
  let templates = $state<MailTemplate[]>([]);
  let fields = $state<SessionField[]>([]);
  let clientFields = $state<ClientField[]>([]);
  let sort = $state<SortState | null>(null);
  let showPassword = $state(false);
  let statementOpen = $state(false);
  let exportOpen = $state(false);
  let exportPass = $state("");
  let exportBusy = $state(false);
  let exportError = $state("");

  async function loadAll(): Promise<void> {
    try {
      [client, sessions, invoices, appointments, kinds, templates, fields, clientFields] = await Promise.all([
        load("client", id), list("session", { client_id: id }), list("invoice", { client_id: id }), list("appointment", { client_id: id }), list("session_kind"), list("mail_template"), list("session_field"), list("client_field"),
      ]);
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();
  const upcoming = $derived(appointments.filter((a) => a.status !== "cancelled" && a.status !== "no_show" && a.date >= today()));
  const filledCustomFields = $derived(
    clientFields
      .map((f) => ({ field: f, value: (client?.custom_fields?.[f.id] ?? "").trim() }))
      .filter((x) => x.value),
  );
  const quotaApproved = $derived(client?.quota_approved ?? 0);
  const quotaWarn = $derived((client?.quota_over ?? 0) > 0 || (client?.quota_left ?? 99) <= 2);

  async function runExport(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (exportBusy || !exportPass || !client) return;
    exportBusy = true; exportError = "";
    let cancelled = false;
    try {
      const filename = `Daten-${client.kuerzel || client.last_name}-${today()}.zip`;
      const args: Commands["export_data"]["args"] & { path?: string } = { client_id: client.id, passphrase: exportPass, filename };
      if (import.meta.env.VITE_CORE_BRIDGE) args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${filename}`;
      const res = await core("export_data", args);
      exportOpen = false;
      toast(`Daten exportiert (${res.files} Dateien im ZIP).`);
    } catch (e) {
      if (errorCode(e) === "cancelled") cancelled = true;
      else exportError = errorText(e);
    } finally {
      if (!cancelled) exportPass = "";
      exportBusy = false;
    }
  }

  const kindOf = $derived(new Map(kinds.map((k) => [k.id, k])));
  const sessionRows = $derived(sortRows(sessions, sort, (s, key) =>
    key === "date" ? s.date : key === "nr" ? s.nr : key === "length" ? (byUnits ? s.units : s.minutes)
      : key === "invoice" ? (s.invoice_id ? invoices.find((i) => i.id === s.invoice_id)?.number ?? 0 : -1) : kindLabel(kindOf.get(s.kind_id ?? ""))));
  const invoiceTemplates = $derived(templates.filter((t) => (t.kind ?? "invoice") === "invoice"));
  const template = $derived(invoiceTemplates.find((t) => t.id === client?.mail_template_id) ?? invoiceTemplates.find((t) => t.is_default) ?? invoiceTemplates[0]);
  const byUnits = $derived((app.practice?.session_measure ?? "units") === "units");
  const practiceDiagnosis = $derived(app.practice?.show_diagnosis ? "angeben" : "nicht angeben");

  // "Sitzungsprotokolle" (Stefan 2026-12-08): all session notes as one PDF, every field or only the public ones.
  let notesOpen = $state(false);
  let notesPublic = $state(false);
  let notes = $state<{ pdf: string; filename: string } | null>(null);
  let notesBusy = $state(false);
  const anyPublic = $derived(fields.some((f) => f.public));

  async function loadNotes(): Promise<void> {
    notesBusy = true;
    try {
      notes = await core("client_notes_pdf", { client_id: id, public_only: notesPublic });
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      notesBusy = false;
    }
  }
  function openNotes(): void { notes = null; notesOpen = true; void loadNotes(); }

  async function saveNotes(): Promise<void> {
    if (!notes) return;
    try {
      if (inTauri) {
        await core("client_notes_export", { client_id: id, public_only: notesPublic, filename: notes.filename });
        toast("PDF gespeichert.");
      } else {
        const a = document.createElement("a");
        a.href = `data:application/pdf;base64,${notes.pdf}`;
        a.download = notes.filename;
        a.click();
      }
    } catch (e) {
      if ((e as { code?: string }).code !== "cancelled") toast(errorText(e), "error");
    }
  }
</script>

{#if error}<p class="msg error" role="alert">{error}</p><p><a href={href("/klienten")}>Zurück zur Liste</a></p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else if client}
  <div class="row"><h1>{client.full_name}{#if client.closed} <span class="tag">abgeschlossen</span>{/if}</h1></div>
  {#if quotaApproved > 0}
    <p class="quota-line">
      <span class="tag" class:warn={quotaWarn} class:ok={!quotaWarn}>
        Kontingent: {client.session_count ?? 0} / {client.quota_covered ?? quotaApproved} Sitzungen
        {#if (client.quota_over ?? 0) > 0}
          ({client.quota_over} darüber)
        {:else if client.quota_left != null}
          ({client.quota_left} übrig)
        {/if}
      </span>
    </p>
  {/if}
  <DestroyClient {client} {sessions} {invoices} {appointments} />

  <div class="tabs" role="tablist" aria-label="Bereiche">
    {#each DETAIL_TABS as [key, label] (key)}
      <button type="button" role="tab" aria-selected={activeTab === key} class:active={activeTab === key} onclick={() => (activeTab = key)}>{label}</button>
    {/each}
  </div>

  {#if activeTab === "uebersicht"}
    {#if client.comment}<div class="card comment"><b>Kommentar:</b> <span class="pre">{client.comment}</span></div>{/if}
    <div class="grid">
      <div class="card">
        <dl>
          <dt>Anrede</dt><dd>{client.salutation_text ?? client.salutation}{#if !client.salutation}{" "}<span class="muted">(automatisch{client.gender ? `, ${GENDERS[client.gender]}` : ""})</span>{/if}</dd>
          <dt>E-Mail</dt><dd>{client.email || "–"}</dd>
          <dt>Telefon</dt><dd>{client.phone || "–"}</dd>
          <dt>Adresse</dt><dd>{[client.street, `${client.zip_code} ${client.city}`.trim()].filter(Boolean).join(", ") || "–"}</dd>
          <dt>Geburtsdatum</dt><dd>{formatDate(client.birth_date) || "–"}</dd>
          <dt>Beruf</dt><dd>{client.occupation || "–"}</dd>
          {#each filledCustomFields as cf (cf.field.id)}
            <dt>{cf.field.label}</dt><dd class:pre={cf.field.multiline}>{cf.value}</dd>
          {/each}
        </dl>
      </div>
      <div class="card">
        <dl>
          <dt>SVNR</dt><dd>{client.svnr_full || client.svnr || "–"}</dd>
          <dt>Krankenkasse</dt><dd>{client.insurer || "–"}</dd>
          <dt>Diagnose</dt><dd>{client.diagnosis || "–"} <span class="muted">(auf Rechnungen: {client.invoice_diagnosis ? (client.invoice_diagnosis === "J" ? "angeben" : "nicht angeben") : `Standard, ${practiceDiagnosis}`})</span></dd>
          <dt>Honorar</dt><dd>{euro(client.unit_fee)}{#if client.fee === null}{" "}<span class="muted">(Standard)</span>{/if}{#if client.pays_cash} · bar{/if}</dd>
          <dt>Kürzel</dt><dd>{client.kuerzel}{#if client.kuerzel_duplicate}{" "}<span class="tag warn">auch bei einer anderen Person</span>{/if}</dd>
          <dt>Beginn</dt><dd>{client.start ? formatDate(client.start) : "–"}{#if client.closed && sessions.length} – {formatDate(sessions.reduce((m, s) => (s.date > m ? s.date : m), ""))}{/if}{#if !client.start}{" "}<span class="muted">(ab der ersten Behandlungssitzung)</span>{/if}</dd>
          <dt>Ärztliche Bestätigung</dt><dd>{#if client.medical_uploaded || client.medical_files?.length}<span class="yes">✓</span> hochgeladen{#if client.medical_seen && client.medical_seen_note}{" "}<span class="muted">(gesehen: {client.medical_seen_note})</span>{/if}{:else if client.medical_seen}<span class="yes">✓</span> gesehen{#if client.medical_seen_note}{" "}<span class="muted">({client.medical_seen_note})</span>{/if}{:else}<span class="nope">✗</span> fehlt{/if}</dd>
          <dt>Behandlungen</dt><dd>{client.session_count ?? 0} <span class="muted">gesamt</span></dd>
          <dt>E-Mail-Vorlage</dt><dd>{template?.name ?? "–"}{#if !client.mail_template_id}{" "}<span class="muted">(Standard)</span>{/if}</dd>
          <dt>Rechnungs-Passwort</dt><dd>{#if showPassword}<code class="pw">{client.invoice_password}</code> <button type="button" class="btn small secondary" onclick={() => (showPassword = false)}>Verbergen</button>
            {:else}<button type="button" class="btn small secondary" onclick={() => (showPassword = true)}>Anzeigen</button>{/if}<br>
            <span class="muted">{term("Der Klientin / dem Klienten persönlich mitteilen.")}</span></dd>
        </dl>
      </div>
    </div>

    <div class="row"><h2>Sitzungen</h2><span><a class="btn small" href={href(`/sitzungen/neu?klient=${id}`)}>+ Sitzung</a></span></div>
    <SessionTable rows={sessionRows} clients={[client]} {kinds} {invoices} {fields} bind:sort onchange={loadAll} empty="Noch keine Sitzungen." />

    <div class="row"><h2>Rechnungen</h2><span><a class="btn small" href={href(`/rechnungen/neu?klient=${id}`)}>Rechnung ohne Sitzung anlegen</a></span></div>
    <!-- The same table, columns and row actions as the Rechnungen list (Stefan 2026-12-08). -->
    <InvoiceTable {invoices} empty="Noch keine Rechnungen." onchange={loadAll} />

    <h2>Videotermin</h2>
    <VideoCard {client} onchange={loadAll} />

    {#if app.practice?.calendar_active && upcoming.length}
      <div class="row"><h2>Nächste Termine</h2><span><a class="btn small secondary" href={href("/kalender")}>Zum Kalender</a></span></div>
      <div class="card">
        <ul class="plain">
          {#each upcoming.slice(0, 6) as a (a.id)}
            <li><strong>{formatDate(a.date)}</strong> · {a.start_time}–{a.end_time}{#if a.title} · {a.title}{/if} · {a.place}</li>
          {/each}
        </ul>
      </div>
    {/if}

    <h2>Dateien</h2>
    <Files type="client" {id} bind:files={client.files} labeled suggestions={CLIENT_FILE_LABELS} onchanged={loadAll} />

    <h2>{term("Informationen für Klient:in")}</h2>
    <ClientInfoCard {client} />
  {:else if activeTab === "berichte"}
    <ClientReports clientId={id} clientDiagnosis={client.diagnosis} />
  {:else if activeTab === "antraege"}
    <ClientApplications clientId={id} {client} onChanged={loadAll} />
  {:else}
    <ClientChronology clientId={id} />
  {/if}
  <div class="actions pagebar">
    <a class="btn" href={href(`/sitzungen/neu?klient=${id}`)}><Icon name="sessions" size={16} /> Neue Sitzung</a>
    <a class="btn" href={href(`/rechnungen/neu?klient=${id}`)}><Icon name="money" size={16} /> Neue Rechnung</a>
    <button type="button" class="btn secondary" onclick={() => (statementOpen = true)} disabled={!sessions.length}
      title="Leistungsnachweis als PDF (ohne Beträge, optional für Krankenkasse)"><Icon name="statement" size={16} /> Leistungsnachweis</button>
    <button type="button" class="btn secondary" onclick={openNotes} disabled={!sessions.length}
      title="Alle Sitzungsnotizen als PDF (alle Felder oder nur die öffentlichen)"><Icon name="note" size={16} /> Sitzungsprotokolle</button>
    <button type="button" class="btn secondary" onclick={() => { exportError = ""; exportPass = ""; exportOpen = true; }}
      title="Alle Daten als ZIP exportieren (DSGVO Art. 15 / 20)"><Icon name="download" size={16} /> Daten exportieren</button>
    <a class="btn secondary" href={href(`/klienten/${id}/bearbeiten`)}><Icon name="edit" size={16} /> Bearbeiten</a>
  </div>
  <StatementDialog bind:open={statementOpen} clientId={id} clientDiagnosis={client.diagnosis} />
{/if}

<Dialog bind:open={notesOpen} big title="Sitzungsprotokolle">
  <div class="actions gap">
    <label><input type="radio" name="notes-scope" value={false} bind:group={notesPublic} onchange={loadNotes}> alle Felder</label>
    <label><input type="radio" name="notes-scope" value={true} bind:group={notesPublic} onchange={loadNotes}> nur öffentliche Felder</label>
  </div>
  {#if notesPublic && !anyPublic}<p class="msg warning">Kein Sitzungsfeld ist als „öffentlich“ markiert (Einstellungen → Sitzungen → Sitzungsfelder): das PDF enthält dann keine Notizen.</p>{/if}
  {#if notesBusy}<p class="muted busy">Wird erstellt</p>{:else if notes}<PdfViewer data={notes.pdf} />{/if}
  <div class="actions gap"><button type="button" class="btn" onclick={saveNotes} disabled={!notes || notesBusy}>PDF speichern</button>
    <button type="button" class="btn secondary" onclick={() => (notesOpen = false)}>Schließen</button></div>
</Dialog>

<Dialog bind:open={exportOpen} title="Daten exportieren (ZIP)">
  {#if exportError}<p class="msg error" role="alert">{exportError}</p>{/if}
  <p>Enthält Stammdaten (Word), alle Sitzungsnotizen, Rechnungs-PDFs, Dateien, Termine und maschinenlesbare Tabellen (CSV/JSON). Der Export ist unverschlüsselt.</p>
  <form onsubmit={runExport}>
    <Field label="Passwort dieses Geräts zur Bestätigung" id="cexp-pass">
      <PasswordInput id="cexp-pass" bind:value={exportPass} disabled={exportBusy} />
    </Field>
    <div class="actions gap">
      <button class="btn" class:busy={exportBusy} disabled={exportBusy || !exportPass}>ZIP speichern …</button>
      <button type="button" class="btn secondary" onclick={() => (exportOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<style>
  .yes { color: var(--ok); font-weight: 700; }
  .nope { color: var(--err); font-weight: 700; }
  .quota-line { margin: 0 0 10px; }
</style>
