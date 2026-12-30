<script lang="ts">
  // Waitlist route: prioritized list of prospective clients, reorder up/down, add/edit/delete,
  // and one-click conversion into a full client record (`waitlist_convert`).
  import type { WaitlistEntry } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { go, href } from "../lib/router.svelte";
  import { core, errorText, list, remove, save, term, toast } from "../lib/state.svelte";
  import Dialog from "../lib/components/Dialog.svelte";
  import Field from "../lib/components/Field.svelte";
  import Hint from "../lib/components/Hint.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import InsurerSelect from "../lib/components/InsurerSelect.svelte";

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let entries = $state<WaitlistEntry[]>([]);

  // Dialog state
  let open = $state(false);
  let editId = $state("");
  let firstName = $state("");
  let lastName = $state("");
  let phone = $state("");
  let email = $state("");
  let insurer = $state("");
  let note = $state("");
  let formError = $state("");

  async function loadAll(): Promise<void> {
    loading = true;
    error = "";
    try {
      entries = await list("waitlist_entry");
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  function openNew(): void {
    editId = "";
    firstName = "";
    lastName = "";
    phone = "";
    email = "";
    insurer = "";
    note = "";
    formError = "";
    open = true;
  }

  function openEdit(w: WaitlistEntry): void {
    editId = w.id;
    firstName = w.first_name;
    lastName = w.last_name;
    phone = w.phone;
    email = w.email;
    insurer = w.insurer;
    note = w.note;
    formError = "";
    open = true;
  }

  function displayName(w: WaitlistEntry): string {
    return `${w.last_name} ${w.first_name}`.trim() || "Ohne Name";
  }

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    if (!firstName.trim() && !lastName.trim()) {
      formError = "Bitte zumindest Vorname oder Nachname angeben.";
      return;
    }
    busy = "save";
    formError = "";
    try {
      await save(
        "waitlist_entry",
        {
          first_name: firstName.trim(),
          last_name: lastName.trim(),
          phone: phone.trim(),
          email: email.trim(),
          insurer: insurer.trim(),
          note,
        },
        editId || undefined,
      );
      open = false;
      toast("Wartelisteneintrag gespeichert.");
      await loadAll();
    } catch (e) {
      formError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function move(i: number, step: number): Promise<void> {
    const j = i + step;
    if (busy || j < 0 || j >= entries.length) return;
    const next = [...entries];
    [next[i], next[j]] = [next[j], next[i]];
    busy = `move-${entries[i].id}`;
    error = "";
    try {
      entries = await core("waitlist_reorder", { ids: next.map((x) => x.id) });
    } catch (e) {
      error = errorText(e);
      await loadAll();
    } finally {
      busy = "";
    }
  }

  async function convert(w: WaitlistEntry): Promise<void> {
    if (busy) return;
    const ok = await ask(
      term(`„${displayName(w)}“ jetzt als Klient:in aufnehmen?`),
      term("Als Klient:in aufnehmen"),
      false,
      [`Kontaktdaten, Krankenkasse und Notiz werden als neue:r ${term("Klient:in")} übernommen.`, "Der Eintrag wird anschließend aus der Warteliste entfernt."],
    );
    if (!ok) return;
    busy = `conv-${w.id}`;
    error = "";
    try {
      const created = await core("waitlist_convert", { id: w.id });
      toast(term("Als Klient:in aufgenommen."));
      go(`/klienten/${created.id}`);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function drop(w: WaitlistEntry): Promise<void> {
    if (busy) return;
    if (!(await ask(`„${displayName(w)}“ von der Warteliste löschen?`, "Löschen", true))) return;
    busy = w.id;
    error = "";
    try {
      await remove("waitlist_entry", w.id);
      if (editId === w.id) open = false;
      toast("Eintrag gelöscht.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<div class="row listhead">
  <h1>Warteliste</h1>
</div>
<div class="tabs" role="navigation" aria-label={term("Bereiche Klient:innen")}>
  <a href={href("/klienten")}>{term("Klient:innen")}</a>
  <a href={href("/warteliste")} class="active" aria-current="page">Warteliste</a>
  <a href={href("/gruppen")}>Familien &amp; Paare</a>
</div>

<Hint>
  <ul>
    <li>Einträge sind nach Priorität gereiht und lassen sich mit ↑ / ↓ verschieben.</li>
    <li>Mit „{term("Als Klient:in aufnehmen")}“ entsteht direkt ein neuer Eintrag unter {term("Klient:innen")} mit den gespeicherten Angaben.</li>
  </ul>
</Hint>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}

<div class="card scroll">
  {#if loading}
    <p class="muted busy">Wird geladen</p>
  {:else if entries.length}
    <table class="reflow">
      <thead>
        <tr>
          <th class="num">#</th>
          <th>Name</th>
          <th>Telefon</th>
          <th>E-Mail</th>
          <th>Krankenkasse</th>
          <th>Notiz</th>
          <th>Reihenfolge</th>
          <th>Aktionen</th>
        </tr>
      </thead>
      <tbody>
        {#each entries as w, i (w.id)}
          <tr>
            <td class="num" data-label="Platz">{i + 1}</td>
            <td data-label="Name">
              <button type="button" class="link" onclick={() => openEdit(w)}>{displayName(w)}</button>
            </td>
            <td data-label="Telefon">{w.phone || "–"}</td>
            <td data-label="E-Mail">{w.email || "–"}</td>
            <td data-label="Krankenkasse">{w.insurer || "–"}</td>
            <td data-label="Notiz" class="wrap muted">{w.note || "–"}</td>
            <td data-label="Reihenfolge">
              <span class="acts">
                <button type="button" class="btn small secondary" disabled={i === 0 || !!busy} aria-label="nach oben" title="Nach oben" onclick={() => move(i, -1)}>↑</button>
                <button type="button" class="btn small secondary" disabled={i === entries.length - 1 || !!busy} aria-label="nach unten" title="Nach unten" onclick={() => move(i, 1)}>↓</button>
              </span>
            </td>
            <td class="rowacts" data-label="Aktionen">
              <button type="button" class="btn small" class:busy={busy === `conv-${w.id}`} disabled={!!busy} onclick={() => convert(w)}>
                {term("Als Klient:in aufnehmen")}
              </button>
              <button type="button" class="act" disabled={!!busy} title="Bearbeiten" aria-label="{displayName(w)} bearbeiten" onclick={() => openEdit(w)}><Icon name="edit" /></button>
              <button type="button" class="act" disabled={!!busy} title="Löschen" aria-label="{displayName(w)} löschen" onclick={() => drop(w)}><Icon name="trash" /></button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else}
    <p class="empty">Die Warteliste ist derzeit leer.</p>
  {/if}
</div>
<div class="actions pagebar">
  <button type="button" class="btn" onclick={openNew} disabled={!!busy}><Icon name="plus" size={16} /> Neuer Eintrag</button>
</div>

<Dialog bind:open title={editId ? "Wartelisteneintrag bearbeiten" : "Neuer Wartelisteneintrag"}>
  {#if formError}<p class="msg error" role="alert">{formError}</p>{/if}
  <form onsubmit={submit} novalidate>
    <div class="inline-fields">
      <Field label="Vorname" id="wl-first">
        <input id="wl-first" type="text" bind:value={firstName} maxlength="100" autocomplete="off">
      </Field>
      <Field label="Nachname" id="wl-last">
        <input id="wl-last" type="text" bind:value={lastName} maxlength="100" autocomplete="off">
      </Field>
    </div>
    <div class="inline-fields">
      <Field label="Telefon" id="wl-phone">
        <input id="wl-phone" type="tel" bind:value={phone} maxlength="100" autocomplete="off">
      </Field>
      <Field label="E-Mail" id="wl-email">
        <input id="wl-email" type="email" bind:value={email} maxlength="200" autocomplete="off">
      </Field>
    </div>
    <Field label="Krankenkasse" id="wl-ins">
      <InsurerSelect id="wl-ins" bind:value={insurer} />
    </Field>
    <Field label="Notiz" id="wl-note" help="z. B. Anliegen, bevorzugte Zeiten, Erreichbarkeit">
      <textarea id="wl-note" rows="4" bind:value={note} maxlength="5000"></textarea>
    </Field>
    <div class="actions gap">
      <button class="btn" class:busy={busy === "save"} disabled={!!busy}>Speichern</button>
      {#if editId}
        <button type="button" class="btn danger" disabled={!!busy} onclick={() => {
          const found = entries.find((x) => x.id === editId);
          if (found) void drop(found);
        }}>Löschen</button>
      {/if}
      <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (open = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>
