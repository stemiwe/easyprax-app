<script lang="ts">
  import type { Appointment, BackupStatus, Client, DiskCheck, Invoice, ReminderDue, ReportReminderItem, Session, Supervision, Training } from "../lib/api";
  import { euro, formatDate, formatDateTime, today } from "../lib/format";
  import { href } from "../lib/router.svelte";
  import { app, core, errorText, list, term, toast } from "../lib/state.svelte";
  import DiskWarnings from "../lib/components/DiskWarnings.svelte";
  import DashCards from "../lib/components/DashCards.svelte";
  import OutdatedDevices from "../lib/components/OutdatedDevices.svelte";
  import RetentionTodo from "../lib/components/RetentionTodo.svelte";
  import Stats from "./Stats.svelte";

  let loading = $state(true);
  let error = $state("");
  let supervisions = $state<Supervision[]>([]);
  let trainings = $state<Training[]>([]);
  let invoices = $state<Invoice[]>([]);
  let sessions = $state<Session[]>([]);
  let clients = $state<Client[]>([]);
  let appointments = $state<Appointment[]>([]);
  let backup = $state<BackupStatus | null>(null);
  let reminders = $state<ReminderDue[]>([]);
  let appReminders = $state<ReportReminderItem[]>([]);
  let remindBusy = $state(false);
  let disk = $state<DiskCheck | null>(null);
  let ackBusy = $state(false);

  // One load for the dashboard and its statistics: every invoice, the open ones picked out here.
  const open = $derived(invoices.filter((i) => i.is_open));
  const overdue = $derived(open.filter((i) => i.is_overdue));
  const unsent = $derived(open.filter((i) => i.not_sent));
  // To-dos (Stefan 2026-12-07; more kinds to follow): sessions without an invoice, overdue invoices, unsent mails.
  const nameOf = $derived(new Map(clients.map((c) => [c.id, `${c.last_name} ${c.first_name}`])));
  const uninvoiced = $derived(sessions.filter((s) => !s.invoice_id));
  // Required session fields still empty (Stefan 2026-12-08: "unvollständig dokumentiert").
  const undocumented = $derived(sessions.filter((s) => s.missing_fields?.length));
  const todayStr = today();
  const calendarActive = $derived(!!app.practice?.calendar_active);
  const todayAppointments = $derived(calendarActive ? appointments.filter((a) => a.date === todayStr && a.status !== "cancelled" && a.status !== "no_show") : []);
  const pastUndocumented = $derived(calendarActive ? appointments.filter((a) => a.client_id && a.status !== "cancelled" && a.status !== "no_show" && a.date < todayStr && !a.session_id) : []);
  const SHOW = 8;
  const anyUrgentReminder = $derived(appReminders.slice(0, SHOW).some((r) => r.urgent));
  const sync = $derived(app.sync);

  async function loadAll(): Promise<void> {
    try {
      const [cl, inv, ses, bak, repRem, dsk] = await Promise.all([
        list("client"), list("invoice"), list("session"),
        core("backup_status", {}), core("reports_reminders", {}), core("disk_check", {}),
      ]);
      clients = cl; invoices = inv; sessions = ses;
      backup = bak; appReminders = repRem.items ?? []; disk = dsk;
      // Optional modules only when switched on
      if (app.practice?.calendar_active) {
        [appointments, reminders] = await Promise.all([list("appointment"), core("calendar_reminders_due", {})]);
      }
      if (app.practice?.supervision_active) supervisions = await list("supervision");
      if (app.practice?.training_active) trainings = await list("training");
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  async function sendReminders(): Promise<void> {
    if (remindBusy || !reminders.length) return;
    remindBusy = true;
    try {
      const res = await core("calendar_reminders_send", { ids: reminders.map((r) => r.id) });
      const count = `${res.sent} ${res.sent === 1 ? "Erinnerung" : "Erinnerungen"}`;
      const detail = res.errors?.[0] ? ` (${res.errors[0]})` : "";
      toast(res.failed ? `${count} gesendet, ${res.failed} fehlgeschlagen.${detail}` : `${count} für morgen gesendet.`, res.failed ? "error" : "ok");
      reminders = await core("calendar_reminders_due", {});
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      remindBusy = false;
    }
  }

  async function ack(): Promise<void> {
    ackBusy = true;
    try { disk = await core("disk_check_ack", {}); } catch (e) { error = errorText(e); } finally { ackBusy = false; }
  }
</script>

<h1>Dashboard</h1>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if disk && disk.supported && disk.warnings.length && !disk.acknowledged}
  <DiskWarnings check={disk} onack={ack} busy={ackBusy} />
{/if}
{#if disk && !disk.supported && !disk.acknowledged}
  <div class="msg warning" role="alert"><strong>Die Verschlüsselung dieses Geräts konnte nicht geprüft werden.</strong>
    Bitte selbst sicherstellen, dass Festplatte und Auslagerung (Swap) verschlüsselt sind.
    <button type="button" class="btn small secondary" disabled={ackBusy} onclick={ack}>Verstanden</button></div>
{/if}
<OutdatedDevices {sync} />
{#if backup?.due}
  {@const warnDays = backup.warn_days ?? 7}
  <div class="msg warning" role="note">
    <strong>{warnDays === 7 ? "Wöchentliche Sicherung fällig." : warnDays === 1 ? "Tägliche Sicherung fällig." : `Sicherung fällig (alle ${warnDays} Tage).`}</strong>
    {backup.last_backup ? `Letzte Sicherung: ${formatDateTime(backup.last_backup)}.` : "Es wurde noch keine Sicherungsdatei (.easyprax) erstellt."}
    <a href={href("/einstellungen/export")}>Sicherung erstellen</a>
  </div>
{/if}
{#if loading}
  <p class="muted busy">Wird geladen</p>
{:else}
  <DashCards {clients} {sessions} {invoices} {supervisions} {trainings} />
  {#if todayAppointments.length || reminders.length}
    <div class="card">
      <div class="row"><h2>Heute im Kalender ({todayAppointments.length})</h2>
        <span class="acts">
          {#if reminders.length}
            <button type="button" class="btn small" class:busy={remindBusy} disabled={remindBusy} onclick={sendReminders}>
              Erinnerungen für morgen senden ({reminders.length})
            </button>
          {/if}
          <a class="btn small secondary" href={href("/kalender")}>Kalender</a>
        </span></div>
      {#if todayAppointments.length}
        <ul class="plain">
          {#each todayAppointments as a (a.id)}
            <li><strong>{a.start_time}–{a.end_time}</strong> · {a.label} <span class="muted">({a.place})</span>
              {#if a.client_id && !a.session_id} · <a href={href(`/sitzungen/neu?klient=${a.client_id}&datum=${a.date}&dauer=${a.minutes}&termin=${a.id}`)}>Dokumentieren</a>{/if}</li>
          {/each}
        </ul>
      {:else}<p class="muted">Heute keine Termine.</p>{/if}
    </div>
  {/if}
  <div class="card todo">
    <h2>To-dos</h2>
    {#if !uninvoiced.length && !overdue.length && !unsent.length && !undocumented.length && !pastUndocumented.length && !appReminders.length}<p class="muted">Nichts zu tun.</p>{/if}
    {#if appReminders.length}
      <h3>Kassenanträge &amp; Kontingente ({appReminders.length})</h3>
      <ul class="plain todo-reminders">
        {#each appReminders.slice(0, SHOW) as r (`${r.kind}-${r.client_id}-${r.application_id ?? ""}`)}
          <li class:has-badge={anyUrgentReminder}>
            {#if anyUrgentReminder}<span class="todo-badge">{#if r.urgent}<span class="tag warn">dringend</span>{/if}</span>{/if}
            <span><a href={href(`/klienten/${r.client_id}`)}>{r.client_name}</a> · {r.text}</span>
          </li>
        {/each}
      </ul>
    {/if}
    {#if pastUndocumented.length}
      <h3>Vergangene Termine ohne Sitzung ({pastUndocumented.length})</h3>
      <ul class="plain">
        {#each pastUndocumented.slice(0, SHOW) as a (a.id)}<li><a href={href(`/sitzungen/neu?klient=${a.client_id}&datum=${a.date}&dauer=${a.minutes}&termin=${a.id}`)}>{formatDate(a.date)} {a.start_time}</a> · {a.label}</li>{/each}
      </ul>
      {#if pastUndocumented.length > SHOW}<p><a href={href("/kalender")}>Alle {pastUndocumented.length} anzeigen</a></p>{/if}
    {/if}
    {#if uninvoiced.length}
      <h3>Sitzungen ohne Rechnung ({uninvoiced.length})</h3>
      <ul class="plain">
        {#each uninvoiced.slice(0, SHOW) as x (x.id)}<li><a href={href(`/sitzungen/${x.id}`)}>{formatDate(x.date)}</a> · {nameOf.get(x.client_id) ?? ""}</li>{/each}
      </ul>
      {#if uninvoiced.length > SHOW}<p><a href={href("/sitzungen?rechnung=ohne")}>Alle {uninvoiced.length} anzeigen</a></p>{/if}
    {/if}
    {#if undocumented.length}
      <h3>Unvollständig dokumentierte Sitzungen ({undocumented.length})</h3>
      <ul class="plain">
        {#each undocumented.slice(0, SHOW) as x (x.id)}<li><a href={href(`/sitzungen/${x.id}/bearbeiten`)}>{formatDate(x.date)}</a> · {nameOf.get(x.client_id) ?? ""}
          <span class="muted">· {x.missing_fields?.length === 1 ? "1 Pflichtfeld fehlt" : `${x.missing_fields?.length} Pflichtfelder fehlen`}</span></li>{/each}
      </ul>
      {#if undocumented.length > SHOW}<p><a href={href("/sitzungen?doku=offen")}>Alle {undocumented.length} anzeigen</a></p>{/if}
    {/if}
    {#if overdue.length}
      <h3>Überfällige Rechnungen ({overdue.length})</h3>
      <ul class="plain">
        {#each overdue.slice(0, SHOW) as i (i.id)}<li><a href={href(`/rechnungen/${i.id}`)}>{i.number}</a> · {i.client_name} · {formatDate(i.date)} · <span class="num">{euro(i.amount)}</span></li>{/each}
      </ul>
      {#if overdue.length > SHOW}<p><a href={href("/rechnungen/ueberfaellig")}>Alle {overdue.length} anzeigen</a></p>{/if}
    {/if}
    {#if unsent.length}
      <h3>Noch nicht verschickt ({unsent.length})</h3>
      <ul class="plain todo-reminders">
        {#each unsent as i (i.id)}<li class="has-badge"><span class="todo-badge wide"><span class="tag warn">E-Mail fehlgeschlagen</span></span><span><a href={href(`/rechnungen/${i.id}`)}>{i.number}</a> · {i.client_name} · {formatDate(i.date)}</span></li>{/each}
      </ul>
    {/if}
  </div>
  <RetentionTodo {clients} />
  <div class="card">
    <h2>Offene Rechnungen ({open.length}){#if overdue.length}&nbsp;· <a href={href("/rechnungen/ueberfaellig")}>{overdue.length} überfällig</a>{/if}</h2>
    <table class="reflow">
      <thead><tr><th>Nr.</th><th>{term("Klient:in")}</th><th class="num">Datum</th><th class="num">Betrag</th></tr></thead>
      <tbody>
        {#each open as i (i.id)}
          <tr><td><a href={href(`/rechnungen/${i.id}`)}>{i.number}</a>{#if i.is_overdue} <span class="tag warn">überfällig</span>{/if}</td><td data-label={term("Klient:in")}>{i.client_name}</td><td class="num" data-label="Datum">{formatDate(i.date)}</td><td class="num" data-label="Betrag">{euro(i.amount)}</td></tr>
        {:else}<tr><td colspan="4" class="muted">keine</td></tr>{/each}
      </tbody>
    </table>
  </div>
  <Stats {sessions} {invoices} {clients} />
  <p class="muted">
    {#if !sync}Synchronisierung: wird geprüft
    {:else if sync.state === "off"}Synchronisierung: aus. Die Daten liegen nur auf diesem Gerät. <a href={href("/einstellungen/geraete")}>Einrichten</a>
    {:else if sync.state === "offline" || sync.state === "error"}Synchronisierung: {sync.error || "nicht erreichbar"} <a href={href("/einstellungen/geraete")}>Details</a>
    {:else}Synchronisierung: {sync.devices} {sync.devices === 1 ? "Gerät" : "Geräte"}, zuletzt {formatDateTime(sync.last_sync) || "noch nie"}{sync.pending ? `, ${sync.pending} Änderungen warten` : ""}. <a href={href("/einstellungen/geraete")}>Details</a>{/if}
    {#if disk && disk.warnings.length && disk.acknowledged} · <a href={href("/einstellungen/sicherheit")}>Hinweise zur Geräteverschlüsselung ({disk.warnings.length})</a>{/if}
  </p>
{/if}

<style>
  .todo-reminders li.has-badge { display: flex; align-items: baseline; gap: 8px; }
  .todo-reminders .todo-badge { flex: 0 0 70px; }
  .todo-reminders .todo-badge.wide { flex: 0 0 auto; }
  .todo-reminders .todo-badge .tag { margin-inline: 0; }
</style>
