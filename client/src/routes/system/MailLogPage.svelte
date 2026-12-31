<script lang="ts">
  import type { Client, MailLog } from "../../lib/api";
  import { formatDateTime } from "../../lib/format";
  import { href } from "../../lib/router.svelte";
  import { app, errorText, list, term } from "../../lib/state.svelte";

  let loading = $state(true);
  let error = $state("");
  let mails = $state<MailLog[]>([]);
  let clients = $state<Map<string, Client>>(new Map());
  let onlyFailed = $state(false);

  async function loadAll(): Promise<void> {
    try {
      const [log, all] = await Promise.all([list("mail_log"), list("client")]);
      mails = log;
      clients = new Map(all.map((c) => [c.id, c]));
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  const failed = $derived(mails.filter((m) => !m.ok).length);
  const shown = $derived(onlyFailed ? mails.filter((m) => !m.ok) : mails);
  const KINDS: Record<string, string> = {
    rechnung: "Rechnung", reminder: "Zahlungserinnerung", test: "Testmail", info: "Informationen",
    invite: "Termineinladung", remind: "Terminerinnerung", cancel: "Terminabsage", video: "Videolink",
  };
</script>

{#if error}<p class="msg error" role="alert">{error}</p>{/if}
<div class="card scroll">
  <fieldset><legend>E-Mail-Protokoll</legend>
  <ul class="explain muted">
    <li>Jede E-Mail, die die Anwendung verschickt hat oder verschicken wollte.</li>
    <li>„An den Mailserver übergeben“ heißt: Der Mailserver hat sie angenommen; ob sie im Postfach ankam, sieht die Anwendung nicht.</li>
    <li>Kopie an mich: <strong>{app.practice?.mail_copy ? "ein" : "aus"}</strong> (<a href={href("/einstellungen/versand")}>E-Mail-Versand</a>).</li>
  </ul>
  <div class="segmented" role="group" aria-label="Was wird gezeigt?"><button type="button" class:on={!onlyFailed} aria-pressed={!onlyFailed} onclick={() => (onlyFailed = false)}>Alle</button><button type="button" class:on={onlyFailed} aria-pressed={onlyFailed} onclick={() => (onlyFailed = true)}>Nicht verschickt ({failed})</button></div>
  {#if loading}<p class="muted busy">Wird geladen</p>
  {:else}
    <table class="reflow">
      <thead><tr><th class="num">Zeit</th><th>Empfänger</th><th>{term("Klient:in")}</th><th>Art</th><th>Betreff</th><th>Ergebnis</th></tr></thead>
      <tbody>
        {#each shown as m (m.id)}
          {@const c = m.client_id ? clients.get(m.client_id) : undefined}
          <tr class:bad={!m.ok}>
            <td class="num">{formatDateTime(m.at)}</td><td data-label="Empfänger">{m.recipient}</td>
            <td data-label={term("Klient:in")}>{#if c}<a href={href(`/klienten/${c.id}`)}>{c.last_name} {c.first_name}</a>{/if}</td>
            <td data-label="Art">{#if m.invoice_id}<a href={href(`/rechnungen/${m.invoice_id}`)}>{KINDS[m.kind] ?? m.kind}</a>{:else}{KINDS[m.kind] ?? m.kind}{/if}</td>
            <td class="wrap" data-label="Betreff">{m.subject}</td>
            <td class="wrap" data-label="Ergebnis">{m.ok ? (m.via === "program" ? "an das Mailprogramm übergeben (dort verschickt)" : "an den Mailserver übergeben") : `nicht verschickt: ${m.error}`}{#if m.copy && m.ok} <span class="muted">(mit Kopie)</span>{/if}</td>
          </tr>
        {:else}<tr><td colspan="6" class="muted">Noch keine E-Mails.</td></tr>{/each}
      </tbody>
    </table>
  {/if}
  </fieldset>
</div>
