<script lang="ts">
  // Couples, families & groups route (`client_group`): CRUD with multi-client checklist picker.
  import type { Client, ClientGroup, ClientGroupKind } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { href } from "../lib/router.svelte";
  import { errorText, list, remove, save, term, toast } from "../lib/state.svelte";
  import Dialog from "../lib/components/Dialog.svelte";
  import Field from "../lib/components/Field.svelte";
  import Hint from "../lib/components/Hint.svelte";
  import Icon from "../lib/components/Icon.svelte";

  const KINDS: { value: ClientGroupKind; label: string }[] = [
    { value: "paar", label: "Paar" },
    { value: "familie", label: "Familie" },
    { value: "gruppe", label: "Gruppe" },
  ];

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let groups = $state<ClientGroup[]>([]);
  let clients = $state<Client[]>([]);

  // Dialog state
  let open = $state(false);
  let editId = $state("");
  let name = $state("");
  let kind = $state<ClientGroupKind>("paar");
  let memberIds = $state<string[]>([]);
  let note = $state("");
  let search = $state("");
  let formError = $state("");

  const clientMap = $derived(new Map(clients.map((c) => [c.id, c])));
  const filteredClients = $derived.by(() => {
    const q = search.trim().toLowerCase();
    return clients.filter((c) => {
      if (!q) return true;
      const full = `${c.last_name} ${c.first_name} ${c.kuerzel}`.toLowerCase();
      return full.includes(q);
    });
  });

  async function loadAll(): Promise<void> {
    loading = true;
    error = "";
    try {
      [groups, clients] = await Promise.all([list("client_group"), list("client")]);
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  function openNew(): void {
    editId = "";
    name = "";
    kind = "paar";
    memberIds = [];
    note = "";
    search = "";
    formError = "";
    open = true;
  }

  function openEdit(g: ClientGroup): void {
    editId = g.id;
    name = g.name;
    kind = g.kind;
    memberIds = [...g.member_ids];
    note = g.note;
    search = "";
    formError = "";
    open = true;
  }

  function toggleMember(cid: string, on: boolean): void {
    memberIds = on ? (memberIds.includes(cid) ? memberIds : [...memberIds, cid]) : memberIds.filter((id) => id !== cid);
  }

  function clientName(c: Client): string {
    return c.full_name || `${c.last_name} ${c.first_name}`.trim();
  }

  async function submit(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    if (!name.trim()) {
      formError = "Bitte einen Namen für die Gruppe eingeben.";
      return;
    }
    busy = "save";
    formError = "";
    try {
      await save(
        "client_group",
        { name: name.trim(), kind, member_ids: memberIds, note },
        editId || undefined,
      );
      open = false;
      toast("Gruppe gespeichert.");
      await loadAll();
    } catch (e) {
      formError = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function drop(g: ClientGroup): Promise<void> {
    if (busy) return;
    if (!(await ask(`Gruppe „${g.name}“ wirklich löschen?`, "Löschen", true))) return;
    busy = g.id;
    error = "";
    try {
      await remove("client_group", g.id);
      if (editId === g.id) open = false;
      toast("Gruppe gelöscht.");
      await loadAll();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }
</script>

<div class="row listhead">
  <h1>Paare, Familien &amp; Gruppen</h1>
</div>
<div class="tabs" role="navigation" aria-label={term("Bereiche Klient:innen")}>
  <a href={href("/klienten")}>{term("Klient:innen")}</a>
  <a href={href("/warteliste")}>Warteliste</a>
  <a href={href("/gruppen")} class="active" aria-current="page">Familien &amp; Paare</a>
</div>

<Hint>
  <ul>
    <li>Verbindet mehrere {term("Klient:innen")} zu einem Paar, einer Familie oder Gruppe.</li>
    <li>Gruppen lassen sich anschließend in Sitzungen und Terminen zuordnen.</li>
  </ul>
</Hint>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}

<div class="card scroll">
  {#if loading}
    <p class="muted busy">Wird geladen</p>
  {:else if groups.length}
    <table class="reflow">
      <thead>
        <tr>
          <th>Name</th>
          <th>Art</th>
          <th>Mitglieder</th>
          <th>Notiz</th>
          <th>Aktionen</th>
        </tr>
      </thead>
      <tbody>
        {#each groups as g (g.id)}
          <tr>
            <td data-label="Name">
              <button type="button" class="link" onclick={() => openEdit(g)}>{g.name}</button>
            </td>
            <td data-label="Art"><span class="tag">{g.kind_label ?? g.kind}</span></td>
            <td data-label="Mitglieder" class="wrap">
              {#if g.member_ids.length}
                {#each g.member_ids as cid, idx (cid)}
                  {#if idx > 0}, {/if}<a href={href(`/klienten/${cid}`)}>{g.member_names?.[idx] ?? clientMap.get(cid)?.full_name ?? cid}</a>
                {/each}
              {:else}
                <span class="muted">–</span>
              {/if}
            </td>
            <td data-label="Notiz" class="wrap muted">{g.note || "–"}</td>
            <td class="rowacts" data-label="Aktionen">
              <button type="button" class="act" disabled={!!busy} title="Bearbeiten" aria-label="{g.name} bearbeiten" onclick={() => openEdit(g)}><Icon name="edit" /></button>
              <button type="button" class="act" disabled={!!busy} title="Löschen" aria-label="{g.name} löschen" onclick={() => drop(g)}><Icon name="trash" /></button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else}
    <p class="empty">Noch keine Paare, Familien oder Gruppen angelegt.</p>
  {/if}
</div>
<div class="actions pagebar">
  <button type="button" class="btn" onclick={openNew} disabled={!!busy}><Icon name="plus" size={16} /> Neue Gruppe</button>
</div>

<Dialog bind:open big title={editId ? "Gruppe bearbeiten" : "Neue Gruppe"}>
  {#if formError}<p class="msg error" role="alert">{formError}</p>{/if}
  <form onsubmit={submit} novalidate>
    <div class="inline-fields">
      <Field label="Name" id="cg-name">
        <input id="cg-name" type="text" bind:value={name} maxlength="150" autocomplete="off" placeholder="z. B. Familie Muster">
      </Field>
      <Field label="Art" id="cg-kind">
        <select id="cg-kind" bind:value={kind}>
          {#each KINDS as k (k.value)}
            <option value={k.value}>{k.label}</option>
          {/each}
        </select>
      </Field>
    </div>

    <div class="field">
      <label for="cg-search">Mitglieder ({memberIds.length} gewählt)</label>
      {#if memberIds.length}
        <div class="icd-chips">
          {#each memberIds as cid (cid)}
            {@const c = clientMap.get(cid)}
            <span class="icd-chip">
              {c ? clientName(c) : cid}
              <button type="button" aria-label="Entfernen" onclick={() => toggleMember(cid, false)}>×</button>
            </span>
          {/each}
        </div>
      {/if}
      <input id="cg-search" type="search" bind:value={search} placeholder={term("Klient:innen filtern …")} autocomplete="off">
      <div class="member-list" role="group" aria-label={term("Klient:innen auswählen")}>
        {#each filteredClients as c (c.id)}
          <label class="member-opt">
            <input type="checkbox" checked={memberIds.includes(c.id)} onchange={(e) => toggleMember(c.id, e.currentTarget.checked)}>
            <span>{clientName(c)} <span class="muted">({c.kuerzel}{#if c.closed} · abgeschlossen{/if})</span></span>
          </label>
        {:else}
          <p class="muted empty">Keine passenden Einträge.</p>
        {/each}
      </div>
    </div>

    <Field label="Notiz (optional)" id="cg-note">
      <textarea id="cg-note" rows="3" bind:value={note} maxlength="5000"></textarea>
    </Field>

    <div class="actions gap">
      <button class="btn" class:busy={busy === "save"} disabled={!!busy}>Speichern</button>
      {#if editId}
        <button type="button" class="btn danger" disabled={!!busy} onclick={() => {
          const found = groups.find((x) => x.id === editId);
          if (found) void drop(found);
        }}>Löschen</button>
      {/if}
      <button type="button" class="btn secondary" disabled={!!busy} onclick={() => (open = false)}>Abbrechen</button>
    </div>
  </form>
</Dialog>

<style>
  .member-list { margin-top: 6px; max-height: 220px; overflow-y: auto; border: 1px solid var(--line); border-radius: 8px; padding: 6px 10px; background: var(--card); display: flex; flex-direction: column; gap: 4px; }
  .member-opt { display: flex; align-items: center; gap: 8px; font-weight: 400; cursor: pointer; padding: 2px 0; }
</style>
