<script lang="ts">
  // Insurer applications (Kassenanträge), approved session quotas (Kontingent), and blank insurer forms for a client.
  import type {
    ApprovedQuota,
    AustrianLand,
    Client,
    Commands,
    InsuranceApplication,
    InsuranceInsurer,
    InsurerForm,
  } from "../api";
  import { ask } from "../confirm.svelte";
  import { demo } from "../env";
  import { formatDate, today } from "../format";
  import { loadIcd } from "../icd";
  import { downloadPdf, printPdf } from "../pdf";
  import { core, errorCode, errorText, list, remove, save, toast } from "../state.svelte";
  import DateInput from "./DateInput.svelte";
  import Dialog from "./Dialog.svelte";
  import Field from "./Field.svelte";
  import IcdInput from "./IcdInput.svelte";
  import Icon from "./Icon.svelte";
  import PdfViewer from "./PdfViewer.svelte";

  let { clientId, client, onChanged }: { clientId: string; client: Client; onChanged?: () => void } = $props();

  const INSURERS: { value: InsuranceInsurer; label: string }[] = [
    { value: "OEGK", label: "ÖGK (Österreichische Gesundheitskasse)" },
    { value: "SVS", label: "SVS (Sozialversicherung der Selbständigen)" },
    { value: "BVAEB", label: "BVAEB (öffentlich Bedienstete, Eisenbahnen & Bergbau)" },
    { value: "KFA", label: "KFA (Krankenfürsorgeanstalt)" },
    { value: "X", label: "Andere Versicherung" },
  ];

  const LAENDER: { value: AustrianLand; label: string }[] = [
    { value: "", label: "– Bundesland wählen –" },
    { value: "B", label: "Burgenland" },
    { value: "K", label: "Kärnten" },
    { value: "N", label: "Niederösterreich" },
    { value: "O", label: "Oberösterreich" },
    { value: "S", label: "Salzburg" },
    { value: "ST", label: "Steiermark" },
    { value: "T", label: "Tirol" },
    { value: "V", label: "Vorarlberg" },
    { value: "W", label: "Wien" },
  ];

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let applications = $state<InsuranceApplication[]>([]);
  let quotas = $state<ApprovedQuota[]>([]);
  let forms = $state<InsurerForm[]>([]);

  // Application dialog
  let appOpen = $state(false);
  let editId = $state("");
  let kind = $state<"E" | "F">("E");
  let insurer = $state<InsuranceInsurer>("OEGK");
  let land = $state<AustrianLand>("");
  let insurerName = $state("");
  let requested = $state("");
  let periodFrom = $state("");
  let periodTo = $state("");
  let diagnosis = $state("");
  let note = $state("");
  let submittedOn = $state("");
  let approvedOn = $state("");
  let approvedSessions = $state("");
  let approvedFrom = $state("");
  let approvedUntil = $state("");
  let rejectedOn = $state("");
  let appError = $state("");

  // Manual quota dialog
  let quotaOpen = $state(false);
  let quotaSessions = $state("10");
  let quotaDate = $state("");
  let quotaNote = $state("");
  let quotaError = $state("");

  // PDF preview dialog (for Datenblatt or Blankoformular)
  let pdfOpen = $state(false);
  let pdfTitle = $state("");
  let pdfData = $state("");
  let pdfFilename = $state("");
  let pdfAppId = $state("");
  let pdfDiag = $state("");
  let pdfError = $state("");

  async function resolveDiagnosisTitles(diag: string): Promise<Record<string, string>> {
    const raw = diag.split(/[,;\s]+/).map((s) => s.trim()).filter(Boolean);
    if (!raw.length) return {};
    try {
      const catalog = await loadIcd();
      const map = new Map(catalog.map(([code, title]) => [code.toUpperCase(), title]));
      const out: Record<string, string> = {};
      for (const code of raw) {
        const up = code.toUpperCase();
        const stripped = up.replace(/[!*+]+$/, "");
        const title = map.get(up) ?? map.get(stripped);
        if (title) {
          out[code] = title;
          if (stripped !== code) out[stripped] = title;
        }
      }
      return out;
    } catch {
      return {};
    }
  }

  async function loadAll(cid: string): Promise<void> {
    loading = true;
    error = "";
    try {
      [applications, quotas, forms] = await Promise.all([
        list("insurance_application", { client_id: cid }),
        list("approved_quota", { client_id: cid }),
        list("insurer_form"),
      ]);
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void loadAll(clientId);
  });

  function guessInsurer(raw: string): { ins: InsuranceInsurer; name: string } {
    const s = raw.trim().toUpperCase();
    if (s.includes("ÖGK") || s.includes("OEGK")) return { ins: "OEGK", name: "" };
    if (s.includes("SVS")) return { ins: "SVS", name: "" };
    if (s.includes("BVAEB")) return { ins: "BVAEB", name: "" };
    if (s.includes("KFA") || s.includes("KFG") || s.includes("KFL") || s.includes("LKUF") || s.includes("KUF")) {
      return { ins: "KFA", name: raw.trim() };
    }
    if (raw.trim()) return { ins: "X", name: raw.trim() };
    return { ins: "OEGK", name: "" };
  }

  function openNewApp(): void {
    const g = guessInsurer(client.insurer ?? "");
    editId = "";
    kind = applications.length > 0 ? "F" : "E";
    insurer = g.ins;
    land = "";
    insurerName = g.name;
    requested = "";
    periodFrom = "";
    periodTo = "";
    diagnosis = client.diagnosis ?? "";
    note = "";
    submittedOn = "";
    approvedOn = "";
    approvedSessions = "";
    approvedFrom = "";
    approvedUntil = "";
    rejectedOn = "";
    appError = "";
    appOpen = true;
  }

  function openEditApp(a: InsuranceApplication): void {
    editId = a.id;
    kind = a.kind;
    insurer = a.insurer;
    land = a.land;
    insurerName = a.insurer_name;
    requested = a.requested !== null ? String(a.requested) : "";
    periodFrom = a.period_from;
    periodTo = a.period_to;
    diagnosis = a.diagnosis;
    note = a.note;
    submittedOn = a.submitted_on;
    approvedOn = a.approved_on;
    approvedSessions = a.approved_sessions !== null ? String(a.approved_sessions) : "";
    approvedFrom = a.approved_from;
    approvedUntil = a.approved_until;
    rejectedOn = a.rejected_on;
    appError = "";
    appOpen = true;
  }

  function parseOptionalInt(s: string): number | null {
    const t = s.trim();
    if (!t) return null;
    const n = Number(t);
    return Number.isInteger(n) ? n : NaN;
  }

  async function saveApp(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const reqNum = parseOptionalInt(requested);
    const appNum = parseOptionalInt(approvedSessions);
    if (Number.isNaN(reqNum)) { appError = "Beantragte Sitzungen: bitte eine ganze Zahl eingeben."; return; }
    if (Number.isNaN(appNum)) { appError = "Bewilligte Sitzungen: bitte eine ganze Zahl eingeben."; return; }
    if (insurer === "OEGK" && !land) { appError = "Bei der ÖGK bitte die Landesstelle wählen."; return; }

    busy = "save-app";
    appError = "";
    try {
      await save(
        "insurance_application",
        {
          client_id: clientId,
          kind,
          insurer,
          land: insurer === "OEGK" ? land : "",
          insurer_name: insurer === "KFA" || insurer === "X" ? insurerName : "",
          requested: reqNum,
          period_from: periodFrom,
          period_to: periodTo,
          diagnosis,
          note,
          submitted_on: submittedOn,
          approved_on: approvedOn,
          approved_sessions: appNum,
          approved_from: approvedFrom,
          approved_until: approvedUntil,
          rejected_on: rejectedOn,
        },
        editId || undefined,
      );
      appOpen = false;
      toast("Kassenantrag gespeichert.");
      await loadAll(clientId);
      onChanged?.();
    } catch (e) {
      appError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteApp(a: InsuranceApplication): Promise<void> {
    if (busy) return;
    if (!(await ask(`${a.kind_label ?? "Antrag"} (${a.insurer_label ?? a.insurer}) wirklich löschen?`, "Löschen", true))) return;
    busy = a.id;
    error = "";
    try {
      await remove("insurance_application", a.id);
      if (editId === a.id) appOpen = false;
      toast("Kassenantrag gelöscht.");
      await loadAll(clientId);
      onChanged?.();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  function openNewQuota(): void {
    quotaSessions = "10";
    quotaDate = today();
    quotaNote = "";
    quotaError = "";
    quotaOpen = true;
  }

  async function saveQuota(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const n = Number(quotaSessions.trim());
    if (!Number.isInteger(n) || n < 1 || n > 500) {
      quotaError = "Bitte eine ganze Zahl zwischen 1 und 500 eingeben.";
      return;
    }
    if (!quotaDate) {
      quotaError = "Bitte ein gültiges Datum eingeben.";
      return;
    }
    busy = "save-quota";
    quotaError = "";
    try {
      await save("approved_quota", {
        client_id: clientId,
        sessions: n,
        approved_on: quotaDate,
        note: quotaNote,
      });
      quotaOpen = false;
      toast("Kontingent hinzugefügt.");
      await loadAll(clientId);
      onChanged?.();
    } catch (e) {
      quotaError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteQuota(q: ApprovedQuota): Promise<void> {
    if (busy) return;
    if (!(await ask(`Kontingent über ${q.sessions} Sitzungen vom ${formatDate(q.approved_on)} löschen?`, "Löschen", true))) return;
    busy = q.id;
    error = "";
    try {
      await remove("approved_quota", q.id);
      toast("Kontingent gelöscht.");
      await loadAll(clientId);
      onChanged?.();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function openAppPdf(a: InsuranceApplication): Promise<void> {
    if (busy) return;
    busy = `pdf-${a.id}`;
    error = "";
    pdfError = "";
    try {
      const diag = a.diagnosis || client.diagnosis || "";
      const diagnosis_titles = await resolveDiagnosisTitles(diag);
      const res = await core("application_pdf", { id: a.id, diagnosis_titles });
      pdfAppId = a.id;
      pdfDiag = diag;
      pdfTitle = `Datenblatt · ${a.kind_label ?? "Antrag"} (${a.insurer_label ?? a.insurer})`;
      pdfData = res.pdf;
      pdfFilename = res.filename;
      pdfOpen = true;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function exportAppPdf(): Promise<void> {
    if (busy || !pdfAppId) return;
    busy = "exp-app";
    pdfError = "";
    try {
      if (demo) {
        downloadPdf(pdfData, pdfFilename);
        toast("PDF wird heruntergeladen.");
      } else {
        const diagnosis_titles = await resolveDiagnosisTitles(pdfDiag);
        const args: Commands["application_export"]["args"] & { path?: string } = {
          id: pdfAppId,
          diagnosis_titles,
          filename: pdfFilename,
        };
        if (import.meta.env.VITE_CORE_BRIDGE) {
          args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${pdfFilename}`;
        }
        await core("application_export", args);
        toast("PDF gespeichert.");
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") pdfError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function downloadForm(f: InsurerForm): Promise<void> {
    if (busy) return;
    busy = `form-${f.id}`;
    error = "";
    try {
      const blob = await core("blob_get", { id: f.file.id });
      const filename = f.file.name || `${f.title}.pdf`;
      if (demo) {
        downloadPdf(blob.data, filename);
      } else {
        const args: { id: string; filename: string; path?: string } = { id: f.file.id, filename };
        if (import.meta.env.VITE_CORE_BRIDGE) {
          args.path = `${import.meta.env.VITE_CORE_BRIDGE_EXPORT_DIR ?? "."}/${filename}`;
        }
        await core("file_export", args);
        toast("Blankoformular gespeichert.");
      }
    } catch (e) {
      if (errorCode(e) !== "cancelled") error = errorText(e);
    } finally {
      busy = "";
    }
  }

  function statusTagClass(status?: InsuranceApplication["status"]): string {
    if (status === "bewilligt") return "tag ok";
    if (status === "eingereicht") return "tag open";
    if (status === "abgelehnt") return "tag warn";
    return "tag draft";
  }
</script>

<div class="row">
  <h2>Kassenanträge &amp; Kontingent</h2>
  <span class="acts">
    <button type="button" class="btn small secondary" onclick={openNewQuota} disabled={!!busy}>+ Kontingent hinzufügen</button>
    <button type="button" class="btn small" onclick={openNewApp} disabled={!!busy}>+ Neuer Antrag</button>
  </span>
</div>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}

<div class="card">
  <div class="quota-bar">
    <div class="quota-stat">
      <span class="muted">Behandlungen</span>
      <strong class="num">{client.session_count ?? 0}</strong>
    </div>
    <div class="quota-stat">
      <span class="muted">Bewilligt</span>
      <strong class="num">{client.quota_approved ?? 0}</strong>
    </div>
    <div class="quota-stat">
      <span class="muted">Abgedeckt gesamt</span>
      <strong class="num">{client.quota_covered ?? "–"}</strong>
    </div>
    <div class="quota-stat">
      <span class="muted">Verbleibend</span>
      <strong class="num">{client.quota_left ?? "–"}</strong>
    </div>
    {#if (client.quota_over ?? 0) > 0}
      <span class="tag warn">{client.quota_over} über Kontingent</span>
    {/if}
  </div>

  {#if quotas.length}
    <div class="scroll quota-list">
      <table class="reflow">
        <thead>
          <tr>
            <th class="num">Bewilligt am</th>
            <th class="num">Sitzungen</th>
            <th>Notiz</th>
            <th>Quelle</th>
            <th>Aktionen</th>
          </tr>
        </thead>
        <tbody>
          {#each quotas as q (q.id)}
            <tr>
              <td class="num" data-label="Bewilligt am">{formatDate(q.approved_on)}</td>
              <td class="num" data-label="Sitzungen">{q.sessions}</td>
              <td data-label="Notiz" class="wrap">{q.note || "–"}</td>
              <td data-label="Quelle">
                {#if q.application_id}
                  <span class="tag ok">automatisch aus Antrag</span>
                {:else}
                  <span class="tag">manuell</span>
                {/if}
              </td>
              <td class="rowacts" data-label="Aktionen">
                {#if !q.application_id}
                  <button type="button" class="act" disabled={!!busy} title="Kontingent löschen" aria-label="Kontingent löschen" onclick={() => deleteQuota(q)}><Icon name="trash" /></button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>

<div class="card scroll">
  {#if loading}
    <p class="muted busy">Wird geladen</p>
  {:else if applications.length}
    <table class="reflow">
      <thead>
        <tr>
          <th>Art</th>
          <th>Träger</th>
          <th class="num">Beantragt</th>
          <th class="num">Bewilligt</th>
          <th>Status</th>
          <th>Aktionen</th>
        </tr>
      </thead>
      <tbody>
        {#each applications as a (a.id)}
          <tr>
            <td data-label="Art">
              <button type="button" class="link" onclick={() => openEditApp(a)}>{a.kind_label ?? (a.kind === "F" ? "Folgeantrag" : "Erstantrag")}</button>
            </td>
            <td data-label="Träger">{a.insurer_label ?? a.insurer}</td>
            <td class="num" data-label="Beantragt">{a.requested ?? "–"}</td>
            <td class="num" data-label="Bewilligt">
              {a.approved_sessions ?? "–"}
              {#if a.approved_until}<span class="muted"> (bis {formatDate(a.approved_until)})</span>{/if}
            </td>
            <td data-label="Status"><span class={statusTagClass(a.status)}>{a.status ?? "in Vorbereitung"}</span></td>
            <td class="rowacts" data-label="Aktionen">
              <button type="button" class="btn small secondary" class:busy={busy === `pdf-${a.id}`} disabled={!!busy} onclick={() => openAppPdf(a)}>Datenblatt PDF</button>
              <button type="button" class="act" disabled={!!busy} title="Bearbeiten" aria-label="Antrag bearbeiten" onclick={() => openEditApp(a)}><Icon name="edit" /></button>
              <button type="button" class="act" disabled={!!busy} title="Löschen" aria-label="Antrag löschen" onclick={() => deleteApp(a)}><Icon name="trash" /></button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else}
    <p class="empty">Noch keine Kassenanträge erfasst.</p>
  {/if}

  {#if forms.length}
    <div class="blank-forms">
      <strong>Blankoformulare:</strong>
      {#each forms as f (f.id)}
        <button type="button" class="btn small secondary" class:busy={busy === `form-${f.id}`} disabled={!!busy} onclick={() => downloadForm(f)}>
          <Icon name="download" size={14} /> {f.title}
        </button>
      {/each}
    </div>
  {/if}
</div>

<Dialog bind:open={appOpen} big title={editId ? "Kassenantrag bearbeiten" : "Neuer Kassenantrag"}>
  {#if appError}<p class="msg error" role="alert">{appError}</p>{/if}
  <form onsubmit={saveApp} novalidate>
    <fieldset>
      <legend>Antrag</legend>
      <div class="inline-fields">
        <Field label="Art" id="ia-kind">
          <select id="ia-kind" bind:value={kind}>
            <option value="E">Erstantrag</option>
            <option value="F">Folgeantrag (Verlängerung)</option>
          </select>
        </Field>
        <Field label="Versicherungsträger" id="ia-insurer">
          <select id="ia-insurer" bind:value={insurer}>
            {#each INSURERS as item (item.value)}
              <option value={item.value}>{item.label}</option>
            {/each}
          </select>
        </Field>
      </div>
      {#if insurer === "OEGK"}
        <Field label="Landesstelle (ÖGK)" id="ia-land">
          <select id="ia-land" bind:value={land}>
            {#each LAENDER as item (item.value)}
              <option value={item.value}>{item.label}</option>
            {/each}
          </select>
        </Field>
      {:else if insurer === "KFA" || insurer === "X"}
        <Field label="Name des Trägers" id="ia-insname">
          <input id="ia-insname" type="text" bind:value={insurerName} maxlength="100" autocomplete="off" placeholder={insurer === "KFA" ? "z. B. KFA Wien" : "Name der Versicherung"}>
        </Field>
      {/if}
      <div class="inline-fields">
        <Field label="Beantragte Sitzungen" id="ia-req">
          <input id="ia-req" class="num" type="number" min="1" max="500" step="1" bind:value={requested}>
        </Field>
        <Field label="Zeitraum von" id="ia-pfrom">
          <DateInput id="ia-pfrom" bind:value={periodFrom} />
        </Field>
        <Field label="Zeitraum bis" id="ia-pto">
          <DateInput id="ia-pto" bind:value={periodTo} />
        </Field>
      </div>
      <Field label="Diagnose (ICD-10)" id="ia-diag">
        <IcdInput id="ia-diag" bind:value={diagnosis} />
      </Field>
      <Field label="Anmerkungen" id="ia-note">
        <textarea id="ia-note" rows="3" bind:value={note} maxlength="10000"></textarea>
      </Field>
    </fieldset>

    <fieldset>
      <legend>Einreichung &amp; Bescheid</legend>
      <div class="inline-fields">
        <Field label="Eingereicht am" id="ia-sub">
          <DateInput id="ia-sub" bind:value={submittedOn} />
        </Field>
        <Field label="Bewilligt am" id="ia-app">
          <DateInput id="ia-app" bind:value={approvedOn} />
        </Field>
        <Field label="Abgelehnt am" id="ia-rej">
          <DateInput id="ia-rej" bind:value={rejectedOn} />
        </Field>
      </div>
      <div class="inline-fields">
        <Field label="Bewilligte Sitzungen" id="ia-appsess" help="Übernimmt das Kontingent automatisch bei Bewilligung.">
          <input id="ia-appsess" class="num" type="number" min="1" max="500" step="1" bind:value={approvedSessions}>
        </Field>
        <Field label="Bewilligung gilt ab" id="ia-appfrom">
          <DateInput id="ia-appfrom" bind:value={approvedFrom} />
        </Field>
        <Field label="Bewilligung gilt bis" id="ia-appuntil">
          <DateInput id="ia-appuntil" bind:value={approvedUntil} />
        </Field>
      </div>
    </fieldset>

    <div class="actions gap">
      <button class="btn" class:busy={busy === "save-app"} disabled={!!busy}>Speichern</button>
      {#if editId}
        <button type="button" class="btn danger" disabled={!!busy} onclick={() => {
          const found = applications.find((x) => x.id === editId);
          if (found) void deleteApp(found);
        }}>Löschen</button>
      {/if}
      <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (appOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={quotaOpen} title="Kontingent hinzufügen">
  {#if quotaError}<p class="msg error" role="alert">{quotaError}</p>{/if}
  <form onsubmit={saveQuota} novalidate>
    <Field label="Bewilligte Sitzungen" id="aq-sess">
      <input id="aq-sess" class="num" type="number" min="1" max="500" step="1" bind:value={quotaSessions}>
    </Field>
    <Field label="Bewilligt am" id="aq-date">
      <DateInput id="aq-date" bind:value={quotaDate} />
    </Field>
    <Field label="Notiz (optional)" id="aq-note">
      <input id="aq-note" type="text" bind:value={quotaNote} maxlength="200" autocomplete="off" placeholder="z. B. Übernahme aus Altakten">
    </Field>
    <div class="actions gap">
      <button class="btn" class:busy={busy === "save-quota"} disabled={!!busy}>Speichern</button>
      <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (quotaOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={pdfOpen} big title={pdfTitle || "Datenblatt"}>
  {#if pdfError}<p class="msg error" role="alert">{pdfError}</p>{/if}
  {#if pdfData}<PdfViewer data={pdfData} />{/if}
  <div class="actions gap">
    <button type="button" class="btn" class:busy={busy === "exp-app"} disabled={!!busy || !pdfAppId} onclick={exportAppPdf}>PDF speichern</button>
    <button type="button" class="btn secondary" disabled={!!busy || !pdfData} onclick={() => void printPdf(pdfData)}>Drucken</button>
    <button type="button" class="btn secondary" onclick={() => (pdfOpen = false)}>Schließen</button>
  </div>
</Dialog>

<style>
  .quota-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 12px 24px; }
  .quota-stat { display: flex; flex-direction: column; gap: 2px; min-width: 96px; }
  .quota-stat strong { font-size: 1.2rem; color: var(--accent); }
  .quota-list { margin-top: 12px; border-top: 1px solid var(--line-soft); padding-top: 10px; }
  .blank-forms { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-top: 12px; padding-top: 10px; border-top: 1px solid var(--line-soft); }
</style>
