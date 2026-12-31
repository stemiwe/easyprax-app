<script lang="ts">
  // Unified reverse-chronological client timeline + manual events (`client_event`) + copy all session notes as plain text.
  import type { ChronologyItem, ClientEventKind } from "../api";
  import { ask } from "../confirm.svelte";
  import { formatDate, today } from "../format";
  import { href } from "../router.svelte";
  import { core, errorText, remove, save, toast } from "../state.svelte";
  import DateInput from "./DateInput.svelte";
  import Dialog from "./Dialog.svelte";
  import Field from "./Field.svelte";
  import Icon from "./Icon.svelte";

  let { clientId }: { clientId: string } = $props();

  const EVENT_KINDS: { value: ClientEventKind; label: string }[] = [
    { value: "notiz", label: "Notiz" },
    { value: "telefonat", label: "Telefonat" },
    { value: "mail", label: "E-Mail" },
    { value: "sonstiges", label: "Sonstiges" },
  ];

  const KIND_LABELS: Record<string, string> = {
    session: "Sitzung",
    invoice: "Rechnung",
    reminder: "Zahlungserinnerung",
    appointment: "Termin",
    report: "Bericht",
    status_finding: "Status",
    test_result: "Test",
    insurance_application: "Kassenantrag",
    mail_log: "E-Mail (Versand)",
    notiz: "Notiz",
    telefonat: "Telefonat",
    mail: "E-Mail",
    sonstiges: "Sonstiges",
  };

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let items = $state<ChronologyItem[]>([]);
  let filterKind = $state("all");
  let query = $state("");

  // Add event dialog
  let eventOpen = $state(false);
  let evDate = $state("");
  let evKind = $state<ClientEventKind>("notiz");
  let evTitle = $state("");
  let evNote = $state("");
  let evError = $state("");

  // Clipboard manual fallback dialog
  let notesOpen = $state(false);
  let notesText = $state("");

  async function loadAll(cid: string): Promise<void> {
    loading = true;
    error = "";
    try {
      const res = await core("client_chronology", { client_id: cid });
      items = res.items;
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void loadAll(clientId);
  });

  const filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return items.filter((item) => {
      if (filterKind !== "all") {
        if (filterKind === "events" && item.ref_type !== "client_event") return false;
        if (filterKind !== "events" && item.ref_type !== filterKind) return false;
      }
      if (!q) return true;
      return (
        item.title.toLowerCase().includes(q) ||
        item.detail.toLowerCase().includes(q) ||
        (KIND_LABELS[item.kind] ?? item.kind).toLowerCase().includes(q)
      );
    });
  });

  function itemLink(item: ChronologyItem): string | null {
    if (item.ref_type === "session") return href(`/sitzungen/${item.ref_id}`);
    if (item.ref_type === "invoice") return href(`/rechnungen/${item.ref_id}`);
    if (item.ref_type === "appointment") return href("/kalender");
    return null;
  }

  function openNewEvent(): void {
    evDate = today();
    evKind = "notiz";
    evTitle = "";
    evNote = "";
    evError = "";
    eventOpen = true;
  }

  async function saveEvent(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    if (!evDate) { evError = "Bitte ein gültiges Datum eingeben."; return; }
    if (!evTitle.trim()) { evError = "Bitte einen Titel eingeben."; return; }
    busy = "save-ev";
    evError = "";
    try {
      await save("client_event", {
        client_id: clientId,
        date: evDate,
        kind: evKind,
        title: evTitle.trim(),
        note: evNote,
      });
      eventOpen = false;
      toast("Ereignis gespeichert.");
      await loadAll(clientId);
    } catch (e) {
      evError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function deleteEvent(item: ChronologyItem): Promise<void> {
    if (busy) return;
    if (!(await ask(`Ereignis „${item.title}“ vom ${formatDate(item.date)} löschen?`, "Löschen", true))) return;
    busy = item.ref_id;
    error = "";
    try {
      await remove("client_event", item.ref_id);
      toast("Ereignis gelöscht.");
      await loadAll(clientId);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function copyAllNotes(): Promise<void> {
    if (busy) return;
    busy = "copy";
    error = "";
    try {
      const res = await core("client_notes_text", { client_id: clientId });
      if (!res.text.trim()) {
        toast("Keine Sitzungsnotizen vorhanden.");
        return;
      }
      try {
        await navigator.clipboard.writeText(res.text);
        toast("Alle Sitzungsnotizen in die Zwischenablage kopiert.");
      } catch {
        notesText = res.text;
        notesOpen = true;
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<div class="row">
  <h2>Verlauf</h2>
  <span class="acts">
    <button type="button" class="btn small secondary" class:busy={busy === "copy"} disabled={!!busy} onclick={copyAllNotes}>Alle Sitzungsnotizen kopieren</button>
    <button type="button" class="btn small" disabled={!!busy} onclick={openNewEvent}>+ Ereignis hinzufügen</button>
  </span>
</div>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}

<div class="card scroll">
  <div class="filters">
    <select aria-label="Art filtern" bind:value={filterKind}>
      <option value="all">Alle Einträge ({items.length})</option>
      <option value="session">Sitzungen</option>
      <option value="invoice">Rechnungen</option>
      <option value="reminder">Zahlungserinnerungen</option>
      <option value="appointment">Termine</option>
      <option value="report">Berichte</option>
      <option value="insurance_application">Kassenanträge</option>
      <option value="mail_log">E-Mail-Versand</option>
      <option value="events">Eigene Ereignisse</option>
    </select>
    <input type="search" aria-label="Im Verlauf suchen" placeholder="Suchen …" bind:value={query}>
  </div>

  {#if loading}
    <p class="muted busy">Wird geladen</p>
  {:else if filtered.length}
    <table class="reflow">
      <thead>
        <tr>
          <th class="num">Datum</th>
          <th>Art</th>
          <th>Titel</th>
          <th>Details</th>
          <th>Aktionen</th>
        </tr>
      </thead>
      <tbody>
        {#each filtered as item (`${item.ref_type}-${item.ref_id}-${item.date}`)}
          {@const link = itemLink(item)}
          <tr>
            <td class="num" data-label="Datum">{formatDate(item.date)}</td>
            <td data-label="Art"><span class="tag">{KIND_LABELS[item.kind] ?? item.kind}</span></td>
            <td data-label="Titel" class="wrap">
              {#if link}
                <a href={link}>{item.title}</a>
              {:else}
                {item.title}
              {/if}
            </td>
            <td data-label="Details" class="wrap muted">{item.detail || "–"}</td>
            <td class="rowacts" data-label="Aktionen">
              {#if item.ref_type === "client_event"}
                <button type="button" class="act" disabled={!!busy} title="Ereignis löschen" aria-label="Ereignis löschen" onclick={() => deleteEvent(item)}><Icon name="trash" /></button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else}
    <p class="empty">{items.length ? "Keine Einträge für diesen Filter." : "Noch keine Einträge im Verlauf."}</p>
  {/if}
</div>

<Dialog bind:open={eventOpen} title="Ereignis hinzufügen">
  {#if evError}<p class="msg error" role="alert">{evError}</p>{/if}
  <form onsubmit={saveEvent} novalidate>
    <div class="inline-fields">
      <Field label="Datum" id="ce-date">
        <DateInput id="ce-date" bind:value={evDate} />
      </Field>
      <Field label="Art" id="ce-kind">
        <select id="ce-kind" bind:value={evKind}>
          {#each EVENT_KINDS as k (k.value)}
            <option value={k.value}>{k.label}</option>
          {/each}
        </select>
      </Field>
    </div>
    <Field label="Titel" id="ce-title">
      <input id="ce-title" type="text" bind:value={evTitle} maxlength="200" autocomplete="off" placeholder="z. B. Rückruf wegen Terminverschiebung">
    </Field>
    <Field label="Notiz (optional)" id="ce-note">
      <textarea id="ce-note" rows="5" bind:value={evNote} maxlength="10000"></textarea>
    </Field>
    <div class="actions gap">
      <button class="btn" class:busy={busy === "save-ev"} disabled={!!busy}>Speichern</button>
      <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (eventOpen = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={notesOpen} big title="Alle Sitzungsnotizen">
  <p class="muted">Die Zwischenablage war nicht verfügbar. Text unten markieren und mit Strg+C kopieren:</p>
  <div class="field">
    <label for="cn-text" class="sr-only">Sitzungsnotizen</label>
    <textarea id="cn-text" rows="16" readonly value={notesText} onfocus={(e) => e.currentTarget.select()}></textarea>
  </div>
  <div class="actions gap">
    <button type="button" class="btn" onclick={() => (notesOpen = false)}>Schließen</button>
  </div>
</Dialog>
