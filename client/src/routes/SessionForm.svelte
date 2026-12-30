<script lang="ts">
  import type { BlobRef, Client, ClientGroup, Session, SessionDuration, SessionField, SessionKind } from "../lib/api";
  import { durationChoices, durationLabel, type DurationChoice } from "../lib/durations";
  import { formatDate, today } from "../lib/format";
  import { kindLabel } from "../lib/kinds";
  import { formatUnits } from "../lib/units";
  import { go, href } from "../lib/router.svelte";
  import { app, core, errorText, list, load, save, term, toast } from "../lib/state.svelte";
  import Hint from "../lib/components/Hint.svelte";
  import Field from "../lib/components/Field.svelte";
  import Files from "../lib/components/Files.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import ClientSelect from "../lib/components/ClientSelect.svelte";
  import Dictation from "../lib/components/Dictation.svelte";
  import RichText from "../lib/components/RichText.svelte";
  import Select2 from "../lib/components/Select2.svelte";
  import SketchDialog from "../lib/components/SketchDialog.svelte";
  import { plainText } from "../lib/richtext";

  let { id = "", clientId = "", initialDate = "", initialMinutes = 0, appointmentId = "" }: { id?: string; clientId?: string; initialDate?: string; initialMinutes?: number; appointmentId?: string } = $props();

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});
  let clients = $state<Client[]>([]);
  let groups = $state<ClientGroup[]>([]);
  let fields = $state<SessionField[]>([]);
  let kinds = $state<SessionKind[]>([]);
  let old = $state<{ label: string; text: string }[]>([]);
  // svelte-ignore state_referenced_locally (the page is created anew for every route)
  let client = $state(clientId);
  let groupId = $state("");
  let files = $state<BlobRef[]>([]);
  let sketchOpen = $state(false);
  // svelte-ignore state_referenced_locally
  let date = $state(initialDate || today());
  let durations = $state<SessionDuration[]>([]);
  // The chosen length as "units|minutes" ("" = none); an old session's own length stays selectable.
  let length = $state("");
  let own = $state<DurationChoice | null>(null);
  const choices = $derived.by(() => {
    const list = durationChoices(durations, app.practice?.minutes_per_unit ?? 50);
    return own && !list.some((c) => c.units === own!.units && c.minutes === own!.minutes) ? [...list, own] : list;
  });
  let kind = $state("");
  // "zählt als Sitzung" / "zählt als Behandlung" of this session (Stefan 2026-12-08): prefilled from the kind; a
  // change of kind prefills them again until the user ticks one of them by hand.
  let sitting = $state(true);
  let treatment = $state(true);
  let touched = $state(false);
  function prefill(): void {
    if (touched) return;
    const k = kinds.find((x) => x.id === kind);
    sitting = k ? k.counts_session !== false : true;
    treatment = k ? k.counts : true;
  }
  let texts = $state<Record<string, string>>({});
  // The live invoice made from this session; without one the form offers "Speichern & Rechnung erstellen".
  let invoiceId = $state<string | null>(null);
  const chosen = $derived(clients.find((c) => c.id === client) ?? null);
  const formatHours = (units: number): string => {
    const minutesPerUnit = app.practice?.minutes_per_unit ?? 50;
    const hours = (units * minutesPerUnit) / 60;
    return hours.toLocaleString("de-AT", { maximumFractionDigits: 1 });
  };

  async function loadAll(): Promise<void> {
    try {
      [clients, groups, fields, kinds, durations] = await Promise.all([list("client"), list("client_group"), list("session_field"), list("session_kind"), list("session_duration")]);
      if (id) {
        const s: Session = await load("session", id);
        client = s.client_id; date = s.date; kind = s.kind_id ?? ""; groupId = s.group_id ?? ""; files = s.files ?? []; invoiceId = s.invoice_id ?? null;
        sitting = s.counts_session ?? true; treatment = s.counts ?? true;
        if (s.units && s.minutes) { own = { units: s.units, minutes: s.minutes }; length = `${s.units}|${s.minutes}`; }
        const current = new Set(fields.map((f) => f.id));
        texts = Object.fromEntries(fields.map((f) => [f.id, s.entries[f.id]?.text ?? ""]));
        old = Object.entries(s.entries).filter(([fid, e]) => !current.has(fid) && e.text).map(([, e]) => ({ label: e.label, text: e.text }));
      } else {
        const matched = initialMinutes ? choices.find((c) => c.minutes === initialMinutes) : undefined;
        if (matched) length = `${matched.units}|${matched.minutes}`;
        else if (initialMinutes) {
          const per = app.practice?.minutes_per_unit || 50;
          const u = Math.max(0.25, Math.round((initialMinutes / per) * 4) / 4);
          own = { units: u, minutes: initialMinutes }; length = `${u}|${initialMinutes}`;
        } else {
          const first = choices[0];
          if (first) length = `${first.units}|${first.minutes}`;
        }
        texts = Object.fromEntries(fields.map((f) => [f.id, ""]));
        // Active clients first, as the Django form orders them.
        clients = [...clients.filter((c) => !c.closed), ...clients.filter((c) => c.closed)];
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    if (!client) e.client = "Dieses Feld ist zwingend erforderlich.";
    if (!date) e.date = "Dieses Feld ist zwingend erforderlich.";
    // Pflichtfeld (Stefan 2026-12-08), as soon as the practice has session kinds at all.
    if (!kind && kinds.length) e.kind = "Bitte eine Dienstleistung auswählen.";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      const entries = Object.fromEntries(fields.map((f) => [f.id, { label: f.label, text: texts[f.id] ?? "" }]));
      const [units, minutes] = length ? length.split("|").map(Number) : [null, null];
      const saved = await save("session", { client_id: client, date, units, minutes, kind_id: kind || null, group_id: groupId || null, files, counts_session: sitting, counts: treatment, ...(appointmentId ? { appointment_id: appointmentId } : {}), entries }, id || undefined);
      const withInvoice = !invoiceId && (ev.submitter as HTMLButtonElement | null)?.value === "invoice";
      if (withInvoice) {
        try {
          // Same as "Rechnung erstellen" on the session page: kind, units from minutes, amount = fee.
          const d = await core("invoice_defaults", { client_id: saved.client_id, session_id: saved.id });
          const inv = await save("invoice", { client_id: saved.client_id, session_id: saved.id, ...d });
          toast("Sitzung gespeichert, Rechnungsentwurf erstellt.");
          go(`/rechnungen/${inv.id}`);
        } catch (err) {
          toast(`Die Sitzung ist gespeichert, die Rechnung aber nicht: ${errorText(err)}`, "error", 10000);
          go(`/sitzungen/${saved.id}`);
        }
        return;
      }
      toast("Gespeichert.");
      go(`/sitzungen/${saved.id}`);
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }
</script>

<h1>{id ? "Sitzung bearbeiten" : "Neue Sitzung"}</h1>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else}
  {#if chosen}
    {@const sits = chosen.sitting_count ?? 0}
    {@const units = chosen.unit_total ?? 0}
    {@const treats = chosen.session_count ?? 0}
    {@const quotaWarn = (chosen.quota_over ?? 0) > 0 || (chosen.quota_left ?? 99) <= 2}
    <div class="card client-summary" data-testid="client-summary">
      <div class="cs-head">
        <a href={href(`/klienten/${chosen.id}`)} class="cs-name">{chosen.full_name}</a>
        {#if chosen.kuerzel}<span class="muted">({chosen.kuerzel})</span>{/if}
        {#if chosen.insurer}<span class="muted">· {chosen.insurer}</span>{/if}
        {#if chosen.diagnosis}<span class="muted">· {chosen.diagnosis}</span>{/if}
        <span class="medical" class:ok={chosen.medical} data-testid="medical">{chosen.medical ? "✓ Ärztliche Bestätigung " + (chosen.medical_uploaded || chosen.medical_files?.length ? "hochgeladen" : "gesehen") : "✗ Keine ärztliche Bestätigung"}</span>
      </div>
      <div class="cs-stats">
        <span><strong>{sits}</strong> {sits === 1 ? "Sitzung" : "Sitzungen"}</span>
        <span><strong>{formatUnits(units)}</strong> {units === 1 ? "Einheit" : "Einheiten"} ({formatHours(units)} Std.)</span>
        <span><strong>{treats}</strong> {treats === 1 ? "Behandlung" : "Behandlungen"}</span>
        {#if (chosen.quota_approved ?? 0) > 0}
          <span class="tag" class:warn={quotaWarn} class:ok={!quotaWarn}>Kontingent: {treats} / {chosen.quota_covered ?? chosen.quota_approved}</span>
        {/if}
        {#if chosen.last_date}<span class="muted">Letzte Sitzung: {formatDate(chosen.last_date)}</span>{/if}
      </div>
    </div>
  {/if}
  <form class="card form wide" onsubmit={submit} novalidate>
    <div class="inline-fields">
      <Field label={term("Klient:in")} id="s-client" error={errors.client}>
        <ClientSelect id="s-client" bind:value={client} {clients} disabled={!!id} />
      </Field>
      <Field label="Datum" id="s-date" error={errors.date}><input id="s-date" type="date" bind:value={date}></Field>
      <Field label="Dauer" id="s-min" error={errors.minutes}>
        <select id="s-min" class:non-sitting={!sitting} bind:value={length}><option value="">–</option>
          {#each choices as c (`${c.units}|${c.minutes}`)}<option value={`${c.units}|${c.minutes}`}>{durationLabel(c)}</option>{/each}</select></Field>
      <Field label="Dienstleistung" id="s-kind" error={errors.kind}>
        <select id="s-kind" bind:value={kind} required={kinds.length > 0} onchange={prefill}><option value="" disabled={kinds.length > 0}>– auswählen –</option>
          {#each kinds as k (k.id)}<option value={k.id}>{kindLabel(k)}</option>{/each}</select>
      </Field>
    </div>
    {#if groups.length}
      <Field label="Familie / Paar / Gruppe (optional)" id="s-group">
        <select id="s-group" bind:value={groupId}>
          <option value="">– keine –</option>
          {#each groups as g (g.id)}<option value={g.id}>{g.name}{g.kind_label ? ` (${g.kind_label})` : ""}</option>{/each}
        </select>
      </Field>
    {/if}
    <div class="inline-fields counting">
      <div class="field check"><label title="Zählt als Sitzung für die Anzahl an Sitzungen, die diese:r {term("Klient:in")} bereits hier war"><input type="checkbox" bind:checked={sitting} onchange={() => (touched = true)}> zählt als Sitzung</label></div>
      <div class="field check"><label title="Zählt als Behandlung für die Krankenkassa, relevant für Antrag auf Kostenrückerstattung und ärztliche Bestätigung."><input type="checkbox" bind:checked={treatment} onchange={() => (touched = true)}> zählt als Behandlung für die Krankenkassa</label></div>
    </div>
    <Hint><ul>
      <li>„zählt als Sitzung“ und „zählt als Behandlung für die Krankenkassa“ kommen aus der Dienstleistung.</li>
      <li>Hier lassen sie sich für diese eine Sitzung ändern.</li>
      <li>Leere „Pflichtfelder“: Sitzung gilt als „unvollständig dokumentiert“ (Liste und Dashboard).</li>
    </ul></Hint>
    {#each fields as f (f.id)}
      <Field label={f.required ? `${f.label} (Pflichtfeld)` : f.label} id="s-f-{f.id}">
        {#if f.field_type === "select"}
          <Select2 id="s-f-{f.id}" options={f.options ?? []} bind:value={texts[f.id]} />
        {:else}
          <RichText id="s-f-{f.id}" label={f.label} rows={f.rows ?? 12} full lists bind:value={texts[f.id]}>
            {#snippet toolbar()}<Dictation target="s-f-{f.id}" bind:value={texts[f.id]} />{/snippet}
          </RichText>
        {/if}
      </Field>
    {/each}
    {#each old as o, i (i)}
      <Field label="{o.label} (Feld gelöscht, Text bleibt erhalten)" id="s-old-{i}"><textarea id="s-old-{i}" rows="3" readonly value={plainText(o.text)}></textarea></Field>
    {/each}
    <div class="field">
      <div class="row files-head">
        <span class="label">Dateien &amp; Skizzen</span>
        <button type="button" class="btn small secondary" onclick={() => (sketchOpen = true)}>Skizze zeichnen</button>
      </div>
      <Files type="session" id="" bind:files addLabel="+ Dateien hinzufügen" />
    </div>
    <div class="actions">
      {#if invoiceId}
        <button class="btn" class:busy disabled={busy}><Icon name="save" size={16} /> Speichern</button>
        <a href={href(`/rechnungen/${invoiceId}`)} class="btn secondary"><Icon name="money" size={16} /> Zur Rechnung</a>
      {:else}
        <!-- the first submit button is what Enter presses -->
        <button class="btn" class:busy disabled={busy} value="invoice"><Icon name="money" size={16} /> Speichern &amp; Rechnung erstellen</button>
        <button class="btn secondary" disabled={busy} value="save"><Icon name="save" size={16} /> Speichern</button>
      {/if}
      <a href={href(id ? `/sitzungen/${id}` : client ? `/klienten/${client}` : "/sitzungen")} class="btn secondary"><Icon name="x" size={16} /> Abbrechen</a></div>
  </form>
  <Hint><ul>
    <li>Überschriften, Felder, Zeilen, Dienstleistungen und Sitzungsdauer: <a href={href("/einstellungen/sitzungen")}>Einstellungen → Sitzungen</a>.</li>
  </ul></Hint>
  <SketchDialog bind:open={sketchOpen} onSaved={(ref) => { files = [...files, ref]; }} />
{/if}

<style>
  .client-summary { border-left: 4px solid var(--accent); padding: 12px 16px; margin-bottom: 14px; display: flex; flex-direction: column; gap: 6px; }
  .cs-head { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 8px; }
  .cs-name { font-weight: 700; font-size: 1.05rem; }
  .cs-stats { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 16px; font-size: .92rem; }
  .medical { color: var(--err); font-weight: 600; font-size: .88rem; margin-left: auto; }
  .medical.ok { color: var(--ok); }
  select.non-sitting { color: var(--muted); opacity: .55; }
  .files-head { margin-bottom: 6px; }
  .label { font-weight: 600; font-size: .9rem; }
</style>
