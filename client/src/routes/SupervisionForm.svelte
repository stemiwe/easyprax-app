<script lang="ts">
  // Optional module "Supervisionen" (0.3): one supervision. Supervisor:in with suggestions from earlier ones, date, hours
  // (decimal with comma, default 1) and, optionally, the session it was about.
  import type { Client, Session, Supervision } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { formatDate, today } from "../lib/format";
  import { supervisorNames } from "../lib/goals";
  import { go, href } from "../lib/router.svelte";
  import { errorText, list, load, remove, save, toast } from "../lib/state.svelte";
  import { formatUnits, parseUnits } from "../lib/units";
  import Field from "../lib/components/Field.svelte";
  import Icon from "../lib/components/Icon.svelte";

  // sessionId: preset when "+ Supervision hinzufügen" on a session page led here.
  let { id = "", sessionId = "" }: { id?: string; sessionId?: string } = $props();

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let errors = $state<Record<string, string>>({});
  let names = $state<string[]>([]);
  let sessions = $state<Session[]>([]);
  let clients = $state<Client[]>([]);
  let supervisor = $state("");
  let date = $state(today());
  let hours = $state("1");
  // svelte-ignore state_referenced_locally (the page is created anew for every route)
  let session = $state(sessionId);
  // svelte-ignore state_referenced_locally
  const backTo = $derived(sessionId ? `/sitzungen/${sessionId}` : "/supervisionen");

  const clientName = $derived(new Map(clients.map((c) => [c.id, `${c.last_name} ${c.first_name}`.trim()])));
  // Newest first; a supervision whose session has been deleted since simply shows "keine".
  const sessionLabel = (s: Session) => `${formatDate(s.date)} · ${clientName.get(s.client_id) ?? ""}`;

  async function loadAll(): Promise<void> {
    try {
      const [all, ss, cs] = await Promise.all([list("supervision"), list("session"), list("client")]);
      names = supervisorNames(all);
      sessions = ss; clients = cs;
      if (id) {
        const x: Supervision = await load("supervision", id);
        supervisor = x.supervisor; date = x.date; hours = formatUnits(x.hours); session = x.session_id ?? "";
      } else if (names.length) {
        // The one used most is the usual supervisor.
        supervisor = names[0];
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
    if (!supervisor.trim()) e.supervisor = "Dieses Feld ist zwingend erforderlich.";
    if (!date) e.date = "Dieses Feld ist zwingend erforderlich.";
    const h = parseUnits(hours);
    if (h === null || Number.isNaN(h) || h <= 0 || h > 24) e.hours = "Bitte die Stunden als Zahl von 0,01 bis 24 eingeben, z. B. 1,5.";
    errors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = true; error = "";
    try {
      await save("supervision", { supervisor: supervisor.trim(), date, hours: h as number, session_id: session || null }, id || undefined);
      toast("Gespeichert.");
      go(backTo);
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function del(): Promise<void> {
    if (busy || !id || !(await ask(`Supervision vom ${formatDate(date)} bei ${supervisor} wirklich löschen?`, "Löschen", true))) return;
    busy = true; error = "";
    try {
      await remove("supervision", id);
      toast("Die Supervision wurde gelöscht.");
      go(backTo);
    } catch (err) {
      error = errorText(err);
      busy = false;
    }
  }
</script>

<h1>{id ? "Supervision bearbeiten" : "Neue Supervision"}</h1>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else}
  <form class="card form wide" onsubmit={submit} novalidate>
    <div class="inline-fields">
      <Field label="Supervisor:in" id="v-name" error={errors.supervisor}>
        <input id="v-name" type="text" bind:value={supervisor} list="v-names" maxlength="200" autocomplete="off">
        <datalist id="v-names">{#each names as n (n)}<option value={n}></option>{/each}</datalist></Field>
      <Field label="Datum" id="v-date" error={errors.date}><input id="v-date" type="date" bind:value={date}></Field>
      <Field label="Stunden" id="v-hours" error={errors.hours}><input id="v-hours" class="num" type="text" inputmode="decimal" bind:value={hours} autocomplete="off"></Field>
    </div>
    <Field label="Sitzung" id="v-session"
      help={["Die Sitzung, um die es ging (Klient:in und Datum).", "Darf leer bleiben, z. B. bei Gruppensupervision.", "Wird die Sitzung später gelöscht, bleibt die Supervision erhalten."]}>
      <select id="v-session" bind:value={session}><option value="">– keine –</option>
        {#each sessions as s (s.id)}<option value={s.id}>{sessionLabel(s)}</option>{/each}</select></Field>
    <div class="actions">
      <button class="btn" class:busy disabled={busy}><Icon name="save" size={16} /> Speichern</button>
      <a href={href(backTo)} class="btn secondary"><Icon name="x" size={16} /> Abbrechen</a>
      {#if id}<button type="button" class="btn secondary" disabled={busy} onclick={del}><Icon name="trash" size={16} /> Löschen</button>{/if}
    </div>
  </form>
{/if}
