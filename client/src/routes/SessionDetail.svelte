<script lang="ts">
  import type { Client, Invoice, Session, SessionKind } from "../lib/api";
  import { ask } from "../lib/confirm.svelte";
  import { formatDate, formatDateTime } from "../lib/format";
  import { go, href } from "../lib/router.svelte";
  import { core, errorText, list, load, remove, save, toast } from "../lib/state.svelte";
  import { kindLabel } from "../lib/kinds";
  import { unitsLabel } from "../lib/units";
  import { toHtml } from "../lib/richtext";
  import Files from "../lib/components/Files.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import SessionSupervisions from "../lib/components/SessionSupervisions.svelte";
  import TimeConfirmation from "../lib/components/TimeConfirmation.svelte";

  let { id }: { id: string } = $props();

  let loading = $state(true);
  let busy = $state(false);
  let error = $state("");
  let session = $state<Session | null>(null);
  let client = $state<Client | null>(null);
  let kind = $state<SessionKind | null>(null);
  let invoice = $state<Invoice | null>(null);

  async function loadAll(): Promise<void> {
    try {
      const s = await load("session", id);
      const [c, kinds] = await Promise.all([load("client", s.client_id), list("session_kind")]);
      invoice = s.invoice_id ? await load("invoice", s.invoice_id) : null;
      session = s; client = c; kind = kinds.find((k) => k.id === s.kind_id) ?? null;
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  /** Makes the invoice draft from this session right away and opens it. */
  async function makeInvoice(): Promise<void> {
    if (!session || busy) return;
    busy = true; error = "";
    try {
      const d = await core("invoice_defaults", { client_id: session.client_id, session_id: session.id });
      const inv = await save("invoice", { client_id: session.client_id, session_id: session.id, ...d });
      go(`/rechnungen/${inv.id}`);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function del(): Promise<void> {
    if (!session || !(await ask(`Sitzung vom ${formatDate(session.date)} mit ihren Notizen und Dateien wirklich löschen?${invoice?.number ? ` Die Rechnung ${invoice.number} bleibt bestehen.` : ""}`, "Löschen", true))) return;
    busy = true; error = "";
    try {
      await remove("session", id);
      toast("Die Sitzung wurde gelöscht.");
      go(`/klienten/${session.client_id}`);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}
{#if loading}<p class="muted busy">Wird geladen</p>
{:else if session && client}
  <div class="row"><h1>Sitzung {formatDate(session.date)} · <a href={href(`/klienten/${client.id}`)}>{client.full_name}</a></h1></div>
  <div class="card">
    <p class="muted">{#if kind}{kindLabel(kind)} · {/if}{#if session.group_name}Gruppe: {session.group_name} · {/if}{#if session.counts === false}zählt nicht als Behandlung für die Krankenkassa · {/if}{#if session.counts_session === false}zählt nicht als Sitzung · {/if}{#if session.units}<span class:non-sitting={session.counts_session === false}>{unitsLabel(session.units)}</span> · {/if}{#if session.minutes}<span class:non-sitting={session.counts_session === false}>{session.minutes} Minuten</span> · {/if}zuletzt geändert {formatDateTime(session.updated_at)}</p>
    {#each session.texts ?? [] as t, i (i)}
      <h2>{t.label}</h2>
      <div class="note"><div>{#if t.text}{@html toHtml(t.text)}{:else}–{/if}</div></div>
    {/each}
  </div>
  <h2>Dateien</h2>
  <Files type="session" {id} bind:files={session.files} />
  <SessionSupervisions sessionId={id} />
  <div class="actions pagebar">
    <a class="btn" href={href(`/sitzungen/${id}/bearbeiten`)}><Icon name="edit" size={16} /> Bearbeiten</a>
    {#if invoice}<a class="btn secondary" href={href(`/rechnungen/${invoice.id}`)}><Icon name="money" size={16} /> Rechnung {invoice.number ?? "(Entwurf)"}</a>
    {:else}<button type="button" class="btn secondary" class:busy disabled={busy} onclick={makeInvoice}><Icon name="money" size={16} /> Rechnung erstellen</button>{/if}
    <TimeConfirmation {session} onmade={(s) => { if (session) session.files = s.files; }} />
    <button type="button" class="btn secondary" disabled={busy} onclick={del}><Icon name="trash" size={16} /> Löschen</button>
  </div>
{/if}

<style>
  .non-sitting { opacity: .55; }
</style>
