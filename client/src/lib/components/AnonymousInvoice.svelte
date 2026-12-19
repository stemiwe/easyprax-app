<script lang="ts">
  // What is left of an invoice after "Daten vernichten": the accounting data, no person, no PDF.
  import type { Invoice } from "../api";
  import { euro, formatDate, formatDateTime } from "../format";
  import { INVOICE_KINDS, PAYMENT_METHODS } from "../texts";
  import { formatUnits } from "../units";
  import StatusBadge from "./StatusBadge.svelte";

  let { invoice: i }: { invoice: Invoice } = $props();
</script>

<div class="row"><h1>Rechnung {i.number} <span class="tag">anonymisiert</span></h1></div>
<div class="card">
  <dl>
    <dt>Datum</dt><dd>{formatDate(i.date)}</dd>
    <dt>Dienstleistung</dt><dd><span class="lines">{i.service || INVOICE_KINDS[i.kind]}</span>{#if i.kind === "T"}, {formatUnits(i.units)} Einheit(en){/if}</dd>
    <dt>Betrag</dt><dd>{euro(i.amount)}</dd>
    <dt>Zahlungsart</dt><dd>{PAYMENT_METHODS[i.payment_method]}</dd>
    <dt>Status</dt><dd><StatusBadge invoice={i} /></dd>
    <dt>Abgeschlossen</dt><dd>{formatDateTime(i.finalized_at)}</dd>
    {#if i.sent_at}<dt>Verschickt</dt><dd>{formatDateTime(i.sent_at)}</dd>{/if}
  </dl>
  <ul class="explain">
    <li>Die Daten der Person wurden nach Ablauf der Aufbewahrungsfrist vernichtet.</li>
    <li>Für die Buchhaltung bleiben Nummer, Datum, Dienstleistung, Einheiten, Betrag und Zahlung.</li>
    <li>Es gibt kein PDF mehr; die Rechnung lässt sich nicht bearbeiten oder verschicken.</li>
  </ul>
</div>

<style>
  .lines { white-space: pre-line; }
</style>
