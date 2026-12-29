<script lang="ts">
  // Kalender (/kalender & /kalender/video): Week / Day / Month / List views, series, overlap warning,
  // ICS export, appointment mails, and "Sitzung dokumentieren".
  import type { Appointment, AppointmentLocation, AppointmentStatus, Client, ClientGroup, MailPreview } from "../lib/api";
  import { addDays, formatDate, today } from "../lib/format";
  import { inTauri } from "../lib/env";
  import { go, href } from "../lib/router.svelte";
  import { app, core, errorText, list, term, toast } from "../lib/state.svelte";
  import ClientSelect from "../lib/components/ClientSelect.svelte";
  import Dialog from "../lib/components/Dialog.svelte";
  import Field from "../lib/components/Field.svelte";
  import Hint from "../lib/components/Hint.svelte";
  import VideoRooms from "./VideoRooms.svelte";

  let { tab = "termine" }: { tab?: string } = $props();

  type View = "week" | "day" | "month" | "list";
  let view = $state<View>("week");
  let anchor = $state(today());
  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let formError = $state("");
  let detailError = $state("");
  let appointments = $state<Appointment[]>([]);
  let clients = $state<Client[]>([]);
  let groups = $state<ClientGroup[]>([]);

  const STATUS_LABEL: Record<AppointmentStatus, string> = {
    planned: "geplant",
    done: "stattgefunden",
    no_show: "Nicht erschienen",
    cancelled: "abgesagt",
  };
  const isInactive = (st: AppointmentStatus) => st === "cancelled" || st === "no_show";

  // Form dialog state
  let formOpen = $state(false);
  let editId = $state("");
  let editSeries = $state(false);
  let editScope = $state<"one" | "following">("one");
  let fClientId = $state("");
  let fGroupId = $state("");
  let fTitle = $state("");
  let fDate = $state(today());
  let fStart = $state("09:00");
  let fMinutes = $state(50);
  let fLocation = $state<AppointmentLocation>("praxis");
  let fLocationText = $state("");
  let fStatus = $state<AppointmentStatus>("planned");
  let fNote = $state("");
  let fRepeat = $state(false);
  let fInterval = $state(1);
  let fRepeatMode = $state<"count" | "until">("count");
  let fCount = $state(10);
  let fUntil = $state(addDays(today(), 90));

  // Detail dialog state
  let selected = $state<Appointment | null>(null);
  let detailOpen = $state(false);
  let deleteScope = $state<"one" | "following">("one");

  // ICS export dialog
  let icsOpen = $state(false);
  let icsNames = $state<"none" | "initials" | "full">("none");
  let icsFrom = $state("");
  let icsTo = $state("");

  // Mail dialog
  let mailOpen = $state(false);
  let mailKind = $state<"invite" | "remind" | "cancel">("invite");
  let mailPreview = $state<MailPreview | null>(null);
  let mailSubject = $state("");
  let mailBody = $state("");

  async function loadAll(): Promise<void> {
    try {
      [appointments, clients, groups] = await Promise.all([list("appointment"), list("client"), list("client_group")]);
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  const WEEKDAYS = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
  const MONTHS = ["Jänner", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];

  function parseIso(iso: string): Date {
    const [y, m, d] = iso.split("-").map(Number);
    return new Date(y, (m || 1) - 1, d || 1);
  }
  function toIso(d: Date): string {
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  }
  function mondayOf(iso: string): string {
    const d = parseIso(iso);
    const dow = (d.getDay() + 6) % 7;
    d.setDate(d.getDate() - dow);
    return toIso(d);
  }

  const weekStart = $derived(mondayOf(anchor));
  const weekDays = $derived(Array.from({ length: 7 }, (_, i) => addDays(weekStart, i)));
  const monthGrid = $derived.by(() => {
    const d = parseIso(anchor);
    const first = new Date(d.getFullYear(), d.getMonth(), 1);
    const start = mondayOf(toIso(first));
    return Array.from({ length: 42 }, (_, i) => addDays(start, i));
  });
  const monthTitle = $derived.by(() => {
    const d = parseIso(anchor);
    return `${MONTHS[d.getMonth()]} ${d.getFullYear()}`;
  });
  const byDate = $derived.by(() => {
    const map = new Map<string, Appointment[]>();
    for (const a of appointments) {
      const arr = map.get(a.date) ?? [];
      arr.push(a);
      map.set(a.date, arr);
    }
    return map;
  });

  // Live overlap check inside the form before saving
  const liveOverlaps = $derived.by(() => {
    if (isInactive(fStatus) || !fDate || !/^\d{2}:\d{2}$/.test(fStart)) return [];
    const toM = (t: string) => { const [h, m] = t.split(":").map(Number); return (h || 0) * 60 + (m || 0); };
    const st = toM(fStart), en = st + (Number(fMinutes) || 50);
    return (byDate.get(fDate) ?? []).filter((a) => {
      if (a.id === editId || isInactive(a.status)) return false;
      const ast = toM(a.start_time), aen = ast + a.minutes;
      return ast < en && aen > st;
    });
  });

  function step(dir: -1 | 1): void {
    if (view === "day") anchor = addDays(anchor, dir);
    else if (view === "week") anchor = addDays(anchor, dir * 7);
    else if (view === "month") {
      const d = parseIso(anchor);
      d.setDate(1);
      d.setMonth(d.getMonth() + dir);
      anchor = toIso(d);
    }
  }

  $effect(() => { if (!formOpen) formError = ""; });
  $effect(() => { if (!detailOpen) detailError = ""; });

  function openNew(date = anchor, start = "09:00"): void {
    editId = ""; editSeries = false; editScope = "one";
    fClientId = ""; fGroupId = ""; fTitle = ""; fDate = date; fStart = start;
    fMinutes = app.practice?.minutes_per_unit ?? 50;
    fLocation = "praxis"; fLocationText = ""; fStatus = "planned"; fNote = "";
    fRepeat = false; fInterval = 1; fRepeatMode = "count"; fCount = 10; fUntil = addDays(date, 90);
    formError = ""; formOpen = true;
  }

  function openEdit(a: Appointment): void {
    editId = a.id; editSeries = !!a.series_id; editScope = "one";
    fClientId = a.client_id ?? ""; fGroupId = a.group_id ?? ""; fTitle = a.title; fDate = a.date; fStart = a.start_time;
    fMinutes = a.minutes; fLocation = a.location; fLocationText = a.location_text;
    fStatus = a.status; fNote = a.note; fRepeat = false;
    detailOpen = false; formError = ""; formOpen = true;
  }

  function openDetail(a: Appointment): void {
    selected = a;
    deleteScope = "one";
    detailError = "";
    detailOpen = true;
  }

  async function submitForm(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    if (!fClientId && !fGroupId && !fTitle.trim()) { formError = "Bitte eine Person, eine Gruppe oder einen Titel angeben."; return; }
    busy = true; formError = "";
    try {
      const fields = {
        client_id: fClientId || null,
        group_id: fGroupId || null,
        title: fTitle.trim(),
        date: fDate,
        start_time: fStart,
        minutes: Number(fMinutes) || 50,
        location: fLocation,
        location_text: fLocationText.trim(),
        status: fStatus,
        note: fNote,
      };
      const repeat = !editId && fRepeat
        ? { interval_weeks: Number(fInterval) || 1, ...(fRepeatMode === "count" ? { count: Number(fCount) || 2 } : { until: fUntil }) }
        : undefined;
      const saved = await core("appointment_save_series", { id: editId || undefined, fields, scope: editSeries ? editScope : "one", repeat });
      formOpen = false;
      toast(saved.length > 1 ? `${saved.length} Termine gespeichert.` : "Termin gespeichert.");
      await loadAll();
    } catch (e) {
      formError = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function removeSelected(): Promise<void> {
    if (!selected || busy) return;
    busy = true; detailError = "";
    try {
      const res = await core("appointment_remove_series", { id: selected.id, scope: selected.series_id ? deleteScope : "one" });
      detailOpen = false; selected = null;
      toast(res.removed > 1 ? `${res.removed} Termine gelöscht.` : "Termin gelöscht.");
      await loadAll();
    } catch (e) {
      detailError = errorText(e);
    } finally {
      busy = false;
    }
  }

  const termCount = (n: number) => `${n} ${n === 1 ? "Termin" : "Termine"}`;

  async function exportIcs(singleId?: string): Promise<void> {
    busy = true;
    try {
      const args = singleId ? { id: singleId, names: "none" as const } : { from: icsFrom || undefined, to: icsTo || undefined, names: icsNames };
      if (inTauri) {
        const res = await core("calendar_export", { ...args, filename: singleId ? "Termin.ics" : `easyPrax-Kalender-${today()}.ics` });
        toast(`${termCount(res.count)} als .ics gespeichert.`);
      } else {
        const res = await core("calendar_ics", args);
        const a = document.createElement("a");
        a.href = `data:text/calendar;charset=utf-8,${encodeURIComponent(res.ics)}`;
        a.download = res.filename;
        a.click();
        toast(`${termCount(res.count)} exportiert.`);
      }
      icsOpen = false;
    } catch (e) {
      if ((e as { code?: string }).code !== "cancelled") toast(errorText(e), "error");
    } finally {
      busy = false;
    }
  }

  async function openMail(kind: "invite" | "remind" | "cancel"): Promise<void> {
    if (!selected) return;
    busy = true; detailError = ""; mailKind = kind;
    try {
      mailPreview = await core("appointment_mail_preview", { id: selected.id, kind });
      mailSubject = mailPreview.subject;
      mailBody = mailPreview.body;
      mailOpen = true;
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      busy = false;
    }
  }

  async function sendMail(mode: "smtp" | "program"): Promise<void> {
    if (!selected || busy) return;
    busy = true;
    try {
      const res = await core("appointment_mail_send", { id: selected.id, kind: mailKind, subject: mailSubject, body: mailBody, mode });
      mailOpen = false;
      toast(mode === "program" ? "Im Mailprogramm geöffnet." : `E-Mail an ${res.to} gesendet.`);
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      busy = false;
    }
  }

  function documentSession(a: Appointment): void {
    detailOpen = false;
    if (a.session_id) {
      go(`/sitzungen/${a.session_id}`);
    } else {
      const q = new URLSearchParams({ datum: a.date, dauer: String(a.minutes), termin: a.id });
      if (a.client_id) q.set("klient", a.client_id);
      go(`/sitzungen/neu?${q.toString()}`);
    }
  }

  const clientMap = $derived(new Map(clients.map((c) => [c.id, c])));
  const selectedClient = $derived(selected?.client_id ? clientMap.get(selected.client_id) ?? null : null);

  async function openVideo(url: string): Promise<void> {
    if (inTauri) {
      try { await core("open_meet", { url }); } catch (e) { toast(errorText(e), "error"); }
    } else {
      window.open(url, "_blank", "noopener");
    }
  }
</script>

<h1>Kalender</h1>
<div class="tabs" role="navigation" aria-label="Kalenderbereiche">
  <a href={href("/kalender")} class:active={tab !== "video"}>Termine</a>
  <a href={href("/kalender/video")} class:active={tab === "video"}>Videolinks</a>
</div>

{#if tab === "video"}
  <VideoRooms />
{:else}
  <div class="row cal-bar">
    <div class="acts">
      <button type="button" class="btn small secondary" class:active={view === "week"} onclick={() => (view = "week")}>Woche</button>
      <button type="button" class="btn small secondary" class:active={view === "day"} onclick={() => (view = "day")}>Tag</button>
      <button type="button" class="btn small secondary" class:active={view === "month"} onclick={() => (view = "month")}>Monat</button>
      <button type="button" class="btn small secondary" class:active={view === "list"} onclick={() => (view = "list")}>Liste</button>
    </div>
    {#if view !== "list"}
      <div class="acts">
        <button type="button" class="btn small secondary" aria-label={view === "day" ? "Voriger Tag" : view === "week" ? "Vorige Woche" : "Voriger Monat"} onclick={() => step(-1)}>←</button>
        <button type="button" class="btn small secondary" onclick={() => (anchor = today())}>Heute</button>
        <button type="button" class="btn small secondary" aria-label={view === "day" ? "Nächster Tag" : view === "week" ? "Nächste Woche" : "Nächster Monat"} onclick={() => step(1)}>→</button>
        <strong>{view === "day" ? formatDate(anchor) : view === "week" ? `${formatDate(weekDays[0])} – ${formatDate(weekDays[6])}` : monthTitle}</strong>
      </div>
    {/if}
    <div class="acts">
      <button type="button" class="btn" onclick={() => openNew()}>+ Termin</button>
      <button type="button" class="btn secondary" onclick={() => (icsOpen = true)}>Export (.ics)</button>
    </div>
  </div>

  {#if error}<p class="msg error" role="alert">{error}</p>{/if}
  {#if loading}<p class="muted busy">Wird geladen</p>
  {:else if view === "week"}
    <div class="cal-week">
      {#each weekDays as day, i (day)}
        <div class="cal-col" class:today={day === today()}>
          <div class="cal-head">
            <span><strong>{WEEKDAYS[i]}</strong> {formatDate(day).slice(0, 6)}</span>
            <button type="button" class="link" title="Neuer Termin an diesem Tag" onclick={() => openNew(day)}>+</button>
          </div>
          <div class="cal-items">
            {#each byDate.get(day) ?? [] as a (a.id)}
              <button type="button" class="cal-ev" class:cancelled={a.status === "cancelled"} class:no-show={a.status === "no_show"} class:overlap={!!a.overlaps?.length} onclick={() => openDetail(a)}>
                <span class="cal-time">{a.start_time}–{a.end_time}{#if a.location === "online"} · Video{/if}</span>
                <span class="cal-label">{a.label}</span>
                {#if a.status === "no_show"}<span class="tag warn">Nicht erschienen</span>{/if}
                {#if a.overlaps?.length}<span class="tag warn">Überschneidung</span>{/if}
              </button>
            {:else}<p class="muted small">–</p>{/each}
          </div>
        </div>
      {/each}
    </div>
  {:else if view === "day"}
    <div class="card">
      <div class="row"><h2>{formatDate(anchor)}</h2><button type="button" class="btn small" onclick={() => openNew(anchor)}>+ Termin</button></div>
      <table class="reflow">
        <thead><tr><th class="num">Zeit</th><th>Termin</th><th>Ort</th><th>Status</th><th>Aktionen</th></tr></thead>
        <tbody>
          {#each byDate.get(anchor) ?? [] as a (a.id)}
            <tr class:muted={isInactive(a.status)}>
              <td class="num" data-label="Zeit">{a.start_time}–{a.end_time}{#if a.overlaps?.length} <span class="tag warn">Überschneidung</span>{/if}</td>
              <td data-label="Termin"><button type="button" class="link" onclick={() => openDetail(a)}>{a.label}</button>{#if a.series_id} <span class="tag">Serie</span>{/if}</td>
              <td data-label="Ort">{a.place}</td>
              <td data-label="Status">{#if a.status === "no_show"}<span class="tag warn">{STATUS_LABEL[a.status]}</span>{:else}{STATUS_LABEL[a.status]}{/if}</td>
              <td data-label="Aktionen">
                {#if a.client_id}<button type="button" class="link" onclick={() => documentSession(a)}>{a.session_id ? "Sitzung" : "Dokumentieren"}</button> · {/if}
                <button type="button" class="link" onclick={() => openEdit(a)}>Bearbeiten</button>
              </td>
            </tr>
          {:else}<tr><td colspan="5" class="muted">Keine Termine an diesem Tag.</td></tr>{/each}
        </tbody>
      </table>
    </div>
  {:else if view === "month"}
    <div class="cal-month">
      {#each WEEKDAYS as w (w)}<div class="cal-mhead">{w}</div>{/each}
      {#each monthGrid as day (day)}
        <div class="cal-cell" class:today={day === today()} class:other={day.slice(0, 7) !== anchor.slice(0, 7)}>
          <div class="cal-cday"><button type="button" class="link" onclick={() => { anchor = day; view = "day"; }}>{Number(day.slice(8, 10))}</button>
            <button type="button" class="link muted" onclick={() => openNew(day)}>+</button></div>
          {#each (byDate.get(day) ?? []).slice(0, 3) as a (a.id)}
            <button type="button" class="cal-pill" class:cancelled={a.status === "cancelled"} class:no-show={a.status === "no_show"} onclick={() => openDetail(a)}>{a.start_time} {a.label}</button>
          {/each}
          {#if (byDate.get(day)?.length ?? 0) > 3}<span class="muted small">+{(byDate.get(day)?.length ?? 0) - 3} weitere</span>{/if}
        </div>
      {/each}
    </div>
  {:else}
    <div class="card scroll">
      <table class="reflow">
        <thead><tr><th class="num">Datum</th><th class="num">Zeit</th><th>Termin</th><th>Ort</th><th>Status</th><th>Aktionen</th></tr></thead>
        <tbody>
          {#each appointments as a (a.id)}
            <tr class:muted={isInactive(a.status)}>
              <td class="num" data-label="Datum">{formatDate(a.date)}</td>
              <td class="num" data-label="Zeit">{a.start_time}–{a.end_time}{#if a.overlaps?.length} <span class="tag warn">Überschneidung</span>{/if}</td>
              <td data-label="Termin"><button type="button" class="link" onclick={() => openDetail(a)}>{a.label}</button>{#if a.series_id} <span class="tag">Serie</span>{/if}</td>
              <td data-label="Ort">{a.place}</td>
              <td data-label="Status">{#if a.status === "no_show"}<span class="tag warn">{STATUS_LABEL[a.status]}</span>{:else}{STATUS_LABEL[a.status]}{/if}</td>
              <td data-label="Aktionen">
                {#if a.client_id}<button type="button" class="link" onclick={() => documentSession(a)}>{a.session_id ? "Sitzung" : "Dokumentieren"}</button> · {/if}
                <button type="button" class="link" onclick={() => openEdit(a)}>Bearbeiten</button>
              </td>
            </tr>
          {:else}<tr><td colspan="6" class="muted">Noch keine Termine.</td></tr>{/each}
        </tbody>
      </table>
    </div>
  {/if}
{/if}

<Dialog bind:open={formOpen} title={editId ? "Termin bearbeiten" : "Neuer Termin"}>
  {#if formError}<p class="msg error" role="alert">{formError}</p>{/if}
  {#if liveOverlaps.length}
    <p class="msg warning" role="status">Überschneidung mit: {liveOverlaps.map((o) => `${o.start_time}–${o.end_time} ${o.label}`).join(", ")}</p>
  {/if}
  <form onsubmit={submitForm}>
    <fieldset>
      <legend>Termin</legend>
      <Field label={`${term("Klient:in")} (optional)`} id="ap-client">
        <ClientSelect id="ap-client" {clients} bind:value={fClientId} />
      </Field>
      {#if groups.length}
        <Field label="Familie / Paar / Gruppe (optional)" id="ap-group">
          <select id="ap-group" bind:value={fGroupId}>
            <option value="">– keine –</option>
            {#each groups as g (g.id)}<option value={g.id}>{g.name}{g.kind_label ? ` (${g.kind_label})` : ""}</option>{/each}
          </select>
        </Field>
      {/if}
      <Field label={fClientId || fGroupId ? "Zusatz / Titel (optional)" : "Titel"} id="ap-title">
        <input id="ap-title" type="text" bind:value={fTitle} maxlength="200" required={!fClientId && !fGroupId} placeholder={fClientId || fGroupId ? "" : "z. B. Supervision, Pause"}>
      </Field>
      <div class="grid">
        <Field label="Datum" id="ap-date"><input id="ap-date" type="date" bind:value={fDate} required></Field>
        <Field label="Beginn" id="ap-start"><input id="ap-start" type="time" bind:value={fStart} required></Field>
        <Field label="Dauer (Minuten)" id="ap-min"><input id="ap-min" type="number" min="5" max="1440" step="5" bind:value={fMinutes} required></Field>
      </div>
      <div class="grid">
        <Field label="Ort" id="ap-loc">
          <select id="ap-loc" bind:value={fLocation}>
            <option value="praxis">Praxis</option>
            <option value="online">Online (Videotermin)</option>
            <option value="other">Anderer Ort</option>
          </select>
        </Field>
        <Field label="Ortsangabe (optional)" id="ap-loctext"><input id="ap-loctext" type="text" bind:value={fLocationText} maxlength="200"></Field>
        <Field label="Status" id="ap-status">
          <select id="ap-status" bind:value={fStatus}>
            <option value="planned">geplant</option>
            <option value="done">stattgefunden</option>
            <option value="no_show">Nicht erschienen</option>
            <option value="cancelled">abgesagt</option>
          </select>
        </Field>
      </div>
      <Field label="Interne Notiz (nie in E-Mails oder .ics)" id="ap-note">
        <textarea id="ap-note" rows="2" bind:value={fNote} maxlength="2000"></textarea>
      </Field>
    </fieldset>

    {#if !editId}
      <fieldset>
        <legend>Wiederholung</legend>
        <Field label="Als Serie anlegen" check><input type="checkbox" bind:checked={fRepeat}></Field>
        {#if fRepeat}
          <div class="grid">
            <Field label="Alle … Wochen" id="ap-int"><input id="ap-int" type="number" min="1" max="12" bind:value={fInterval}></Field>
            <Field label="Ende" id="ap-rmode">
              <select id="ap-rmode" bind:value={fRepeatMode}>
                <option value="count">nach Anzahl</option>
                <option value="until">bis Datum</option>
              </select>
            </Field>
            {#if fRepeatMode === "count"}
              <Field label="Anzahl Termine (max. 104)" id="ap-cnt"><input id="ap-cnt" type="number" min="2" max="104" bind:value={fCount}></Field>
            {:else}
              <Field label="Bis einschließlich" id="ap-until"><input id="ap-until" type="date" bind:value={fUntil}></Field>
            {/if}
          </div>
        {/if}
      </fieldset>
    {:else if editSeries}
      <fieldset>
        <legend>Serientermin</legend>
        <label><input type="radio" name="edit-scope" value="one" bind:group={editScope}> Nur diesen Termin ändern</label><br>
        <label><input type="radio" name="edit-scope" value="following" bind:group={editScope}> Diesen und alle folgenden Termine verschieben / ändern</label>
      </fieldset>
    {/if}

    <div class="actions">
      <button class="btn" class:busy disabled={busy}>Speichern</button>
      <button type="button" class="btn secondary" onclick={() => (formOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={detailOpen} title={selected?.label ?? "Termin"}>
  {#if detailError}<p class="msg error" role="alert">{detailError}</p>{/if}
  {#if selected}
    <dl>
      <dt>Zeit</dt><dd>{formatDate(selected.date)}, {selected.start_time}–{selected.end_time} ({selected.minutes} Min.)</dd>
      {#if selected.group_name}<dt>Gruppe</dt><dd>{selected.group_name}</dd>{/if}
      <dt>Ort</dt><dd>{selected.place}</dd>
      <dt>Status</dt><dd>{#if selected.status === "no_show"}<span class="tag warn">{STATUS_LABEL[selected.status]}</span>{:else}{STATUS_LABEL[selected.status]}{/if}{#if selected.series_id} · <span class="tag">Serientermin</span>{/if}</dd>
      {#if selected.note}<dt>Notiz</dt><dd class="pre">{selected.note}</dd>{/if}
    </dl>
    {#if selected.overlaps?.length}<p class="msg warning">Dieser Termin überschneidet sich mit einem anderen Termin.</p>{/if}
    <div class="actions gap">
      {#if selected.client_id}
        <button type="button" class="btn" onclick={() => documentSession(selected!)}>{selected.session_id ? "Sitzung öffnen" : "Sitzung dokumentieren"}</button>
      {/if}
      {#if selected.location === "online" && selectedClient?.video_links}
        <button type="button" class="btn secondary" onclick={() => openVideo(selectedClient!.video_links!.therapist)}>Videotermin öffnen</button>
      {/if}
      <button type="button" class="btn secondary" onclick={() => openEdit(selected!)}>Bearbeiten</button>
      <button type="button" class="btn secondary" onclick={() => exportIcs(selected!.id)}>Als .ics</button>
    </div>
    {#if selected.client_id}
      <div class="actions gap">
        <button type="button" class="btn small secondary" disabled={busy} onclick={() => openMail("invite")}>Einladung senden</button>
        <button type="button" class="btn small secondary" disabled={busy} onclick={() => openMail("remind")}>Erinnerung senden</button>
        <button type="button" class="btn small secondary" disabled={busy} onclick={() => openMail("cancel")}>Absage senden</button>
      </div>
    {/if}
    {#if selected.series_id}
      <p class="small">
        <label><input type="radio" name="del-scope" value="one" bind:group={deleteScope}> Nur diesen Termin löschen</label> ·
        <label><input type="radio" name="del-scope" value="following" bind:group={deleteScope}> Diesen und alle folgenden löschen</label>
      </p>
    {/if}
    <div class="actions gap">
      <button type="button" class="link danger" disabled={busy} onclick={removeSelected}>Löschen</button>
      <button type="button" class="btn secondary" onclick={() => (detailOpen = false)}>Schließen</button>
    </div>
  {/if}
</Dialog>

<Dialog bind:open={icsOpen} title="Kalender exportieren (.ics)">
  <Hint><ul>
    <li>Exportiert geplante und stattgefundene Termine im iCalendar-Format (.ics).</li>
    <li>Standardmäßig werden keine Namen exportiert (Datenschutz); interne Notizen sind nie enthalten.</li>
  </ul></Hint>
  <Field label={term("Beschriftung von Klient:innenterminen")} id="ics-names">
    <select id="ics-names" bind:value={icsNames}>
      <option value="none">Neutral („Termin“, ohne Namen)</option>
      <option value="initials">Nur Kürzel („Termin NiMu“)</option>
      <option value="full">Vollständiger Name</option>
    </select>
  </Field>
  <div class="grid">
    <Field label="Von (optional)" id="ics-from"><input id="ics-from" type="date" bind:value={icsFrom}></Field>
    <Field label="Bis (optional)" id="ics-to"><input id="ics-to" type="date" bind:value={icsTo}></Field>
  </div>
  <div class="actions gap">
    <button type="button" class="btn" class:busy disabled={busy} onclick={() => exportIcs()}>Als .ics speichern …</button>
    <button type="button" class="btn secondary" onclick={() => (icsOpen = false)}>Abbrechen</button>
  </div>
</Dialog>

<Dialog bind:open={mailOpen} title="Termin-E-Mail senden">
  {#if mailPreview}
    <p class="muted">An: <strong>{mailPreview.to || "(keine E-Mail-Adresse)"}</strong>{#if mailPreview.attachment} · Anhang: {mailPreview.attachment}{/if}</p>
    <Field label="Betreff" id="am-sub"><input id="am-sub" type="text" bind:value={mailSubject}></Field>
    <Field label="Text" id="am-body"><textarea id="am-body" rows="8" bind:value={mailBody}></textarea></Field>
    <div class="actions gap">
      <button type="button" class="btn" class:busy disabled={busy || !mailPreview.to} onclick={() => sendMail("smtp")}>Direkt senden</button>
      <button type="button" class="btn secondary" disabled={busy} onclick={() => sendMail("program")}>Als Mail öffnen</button>
      <button type="button" class="btn secondary" onclick={() => (mailOpen = false)}>Abbrechen</button>
    </div>
  {/if}
</Dialog>

<style>
  .cal-bar { margin-bottom: .75rem; flex-wrap: wrap; gap: .5rem; }
  .cal-bar .btn.active { background: var(--accent); color: var(--on-accent); border-color: var(--accent); }
  .cal-bar .btn.active:hover { background: var(--accent-dark); color: var(--on-accent); border-color: var(--accent-dark); }
  .cal-week { display: grid; grid-template-columns: repeat(7, minmax(0, 1fr)); gap: .5rem; }
  @media (max-width: 900px) { .cal-week { grid-template-columns: 1fr; } }
  .cal-col { background: var(--card); border: 1px solid var(--line); border-radius: .5rem; padding: .5rem; min-height: 12rem; }
  .cal-col.today { border-color: var(--accent); box-shadow: inset 0 2px 0 var(--accent); }
  .cal-head { display: flex; justify-content: space-between; align-items: center; margin-bottom: .4rem; font-size: .9rem; }
  .cal-items { display: flex; flex-direction: column; gap: .35rem; }
  .cal-ev { text-align: left; border: 1px solid var(--line); border-left: 3px solid var(--accent); background: var(--bg); border-radius: .35rem; padding: .35rem .45rem; cursor: pointer; font: inherit; color: inherit; display: flex; flex-direction: column; gap: .1rem; }
  .cal-ev:hover { border-color: var(--accent); }
  .cal-ev.cancelled { opacity: .55; text-decoration: line-through; }
  .cal-ev.no-show { opacity: .72; border-left-style: dashed; border-left-color: var(--err); }
  .cal-ev.overlap { border-left-color: var(--err); }
  .cal-time { font-size: .78rem; color: var(--muted); }
  .cal-label { font-size: .88rem; font-weight: 600; overflow: hidden; text-overflow: ellipsis; }
  .cal-month { display: grid; grid-template-columns: repeat(7, minmax(0, 1fr)); gap: 2px; background: var(--line); border: 1px solid var(--line); border-radius: .5rem; overflow: hidden; }
  .cal-mhead { background: var(--bg); padding: .35rem .5rem; font-weight: 600; font-size: .85rem; text-align: center; }
  .cal-cell { background: var(--card); min-height: 5.5rem; padding: .3rem; display: flex; flex-direction: column; gap: .2rem; }
  .cal-cell.other { opacity: .45; }
  .cal-cell.today { box-shadow: inset 0 2px 0 var(--accent); }
  .cal-cday { display: flex; justify-content: space-between; font-size: .85rem; }
  .cal-pill { text-align: left; font-size: .78rem; padding: .1rem .3rem; border: 0; border-left: 2px solid var(--accent); background: var(--bg); color: inherit; cursor: pointer; border-radius: .2rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .cal-pill.cancelled { opacity: .5; text-decoration: line-through; }
  .cal-pill.no-show { opacity: .68; border-left-color: var(--err); }
  .small { font-size: .85rem; }
</style>
