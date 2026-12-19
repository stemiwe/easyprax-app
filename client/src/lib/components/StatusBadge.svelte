<script lang="ts">
  import type { Invoice } from "../api";
  import { formatDate } from "../format";
  let { invoice: i }: { invoice: Invoice } = $props();
  // Colours (Stefan 2026-12-08): Entwurf blue, offen yellow, überfällig red, bezahlt green. Cash and card are paid on
  // the spot: "bezahlt" with the invoice date (the payment method has its own column now). Overdue is no status of
  // its own: an open invoice past due shows "offen" and "überfällig".
</script>

{#if i.status === "entwurf"}<span class="tag draft">Entwurf</span>
{:else if i.status === "bar"}<span class="tag ok">bezahlt {formatDate(i.paid_on ?? i.date)}</span>
{:else if i.status === "bezahlt"}<span class="tag ok">bezahlt {formatDate(i.paid_on)}</span>
{:else}<span class="tag open">offen</span>{#if i.is_overdue} <span class="tag warn">überfällig</span>{/if}{/if}
{#if i.not_sent} <span class="tag warn">nicht verschickt</span>{/if}
