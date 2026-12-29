<script lang="ts">
  // The cards at the top of the dashboard (Stefan 2026-12-17): Klient:innen and Rechnungen always, Supervisionen and
  // Ausbildungen only when switched on in the settings. Each has a small pie. A card is one link to its list (the
  // title link is stretched over the card); a link inside (setting) sits above it. Phone: no frames, no pies.
  import type { Client, Invoice, Session, Supervision, Training } from "../api";
  import { clientCard, goalSlices, invoiceCard } from "../dashcards";
  import { euro, formatDate, sumMoney, today } from "../format";
  import { supervisionCount, trainingCount } from "../goals";
  import { href } from "../router.svelte";
  import { app, term } from "../state.svelte";
  import { formatUnits } from "../units";
  import Icon from "./Icon.svelte";
  import MiniPie from "./MiniPie.svelte";

  let { clients, sessions, invoices, supervisions, trainings }: { clients: Client[]; sessions: Session[]; invoices: Invoice[]; supervisions: Supervision[]; trainings: Training[] } = $props();

  const year = today().slice(0, 4);
  const p = $derived(app.practice);
  const cl = $derived(clientCard(clients, sessions, year));
  const iv = $derived(invoiceCard(invoices, year));
  const sup = $derived(p?.supervision_active ? supervisionCount(supervisions, p.supervision_hours, p.supervision_period, { years: p.supervision_years, from: p.supervision_from, until: p.supervision_until }) : null);
  const tr = $derived(p?.training_active ? trainingCount(trainings, p.trainings_needed, p.trainings_until, p.trainings_from) : null);
  const supPie = $derived(sup?.needed ? goalSlices(sup.done, sup.needed) : null);
  const trPie = $derived(tr?.needed ? goalSlices(tr.ects, tr.needed) : null);
  const count = $derived(2 + (sup ? 1 : 0) + (tr ? 1 : 0));
  const money = (items: Invoice[]) => euro(sumMoney(items.map((i) => i.amount))) || "0,00 €";
</script>

<div class="cards" style:--n={count}>
  <div class="card dash">
    <div class="body">
      <h2><a class="stretch" href={href("/klienten")}><span class="ico"><Icon name="users" size={20} /></span>{term("Klient:innen")}</a></h2>
      <ul class="figs">
        <li><span class="k">dieses Jahr</span><b class="num v">{cl.thisYear}</b></li>
        <li><span class="k">aktive</span><b class="num v">{cl.active}</b></li>
        <li><span class="k">gesamt</span><b class="num v">{cl.total}</b></li>
      </ul>
    </div>
    <MiniPie title="{term("Klient:innen")}: {cl.active} aktive, {cl.closed} abgeschlossen" slices={[{ value: cl.active, color: "--accent" }, { value: cl.closed, color: "--line" }]} />
  </div>

  <div class="card dash" class:alert={iv.overdue.length > 0}>
    <div class="body">
      <h2><a class="stretch" href={href("/rechnungen")}><span class="ico"><Icon name="money" size={20} /></span>Rechnungen</a></h2>
      <ul class="figs invfigs">
        <li><span class="k">dieses Jahr</span><span class="num amt">{iv.thisYear ? money(iv.thisYearItems) : ""}</span><b class="num v">{iv.thisYear}</b></li>
        <li><span class="k">offen</span><span class="num amt">{money(iv.open)}</span><b class="num v">{iv.open.length}</b></li>
        <li class="late"><span class="k">überfällig</span><span class="num amt">{iv.overdue.length ? money(iv.overdue) : ""}</span><b class="num v">{iv.overdue.length}</b></li>
      </ul>
    </div>
    <MiniPie title="Rechnungen: {iv.paid} bezahlt, {iv.openNotOverdue} offen, {iv.overdueCount} überfällig" slices={[{ value: iv.paid, color: "--accent" }, { value: iv.openNotOverdue, color: "--warn" }, { value: iv.overdueCount, color: "--err" }]} />
  </div>

  {#if sup}
    <div class="card dash">
      <div class="body">
        <h2><a class="stretch" href={href("/supervisionen")}><span class="ico"><Icon name="supervision" size={20} /></span>Supervisionen</a></h2>
        <p class="big"><b class="num">{sup.needed ? `${formatUnits(sup.done)} von ${formatUnits(sup.needed)}` : formatUnits(sup.done)}</b> Stunden</p>
        <p class="muted small">{sup.period}{#if supPie}{" · "}{supPie.percent} %{/if}</p>
        {#if !sup.needed}<p class="small"><a class="above" href={href("/einstellungen/supervisionen")}>Ziel in den Einstellungen festlegen</a></p>{/if}
      </div>
      {#if supPie && sup.needed}<MiniPie title="Supervisionen: {sup.label}, {supPie.percent} %" slices={[{ value: supPie.done, color: sup.reached ? "--ok" : "--accent" }, { value: supPie.missing, color: "--line" }]} />{/if}
    </div>
  {/if}

  {#if tr}
    <div class="card dash" class:alert={tr.tone === "err"}>
      <div class="body">
        <h2><a class="stretch" href={href("/ausbildungen")}><span class="ico"><Icon name="training" size={20} /></span>Ausbildungen</a></h2>
        <p class="big"><b class="num">{tr.needed ? `${formatUnits(tr.ects)} von ${formatUnits(tr.needed)}` : formatUnits(tr.ects)}</b> ECTS</p>
        <p class="muted small">{tr.count} {tr.count === 1 ? "Ausbildung" : "Ausbildungen"}{#if tr.until} · bis {formatDate(tr.until)}{/if}{#if trPie} · {trPie.percent} %{/if}</p>
        {#if tr.state}<p class="small state {tr.tone}">{tr.state}</p>{/if}
        {#if !tr.needed}<p class="small"><a class="above" href={href("/einstellungen/ausbildungen")}>Ziel in den Einstellungen festlegen</a></p>{/if}
      </div>
      {#if trPie && tr.needed}<MiniPie title="Ausbildungen: {tr.label}, {trPie.percent} %" slices={[{ value: trPie.done, color: tr.reached ? "--ok" : tr.expired ? "--err" : "--accent" }, { value: trPie.missing, color: "--line" }]} />{/if}
    </div>
  {/if}
</div>

<style>
  .cards { display: grid; grid-template-columns: repeat(var(--n), minmax(0, 1fr)); gap: 16px; margin-bottom: 16px; }
  .card.dash { position: relative; display: flex; align-items: center; justify-content: space-between; gap: 12px; margin: 0; padding: 14px 16px; border-top: 4px solid var(--brand); transition: box-shadow .15s; }
  .card.dash:hover { box-shadow: 0 4px 14px color-mix(in srgb, var(--text) 22%, transparent); }
  .card.dash.alert { border-top-color: var(--err); }
  .body { flex: 1 1 auto; min-width: 0; }
  h2 { margin: 0 0 6px; font-size: 1.05rem; }
  .stretch { color: var(--accent); text-decoration: none; display: inline-flex; align-items: center; gap: 8px; }
  .stretch::after { content: ""; position: absolute; inset: 0; }
  .stretch:focus-visible { outline: 3px solid var(--accent); outline-offset: 2px; border-radius: 6px; }
  .ico { display: inline-flex; color: var(--accent); }
  .figs { list-style: none; margin: 0; padding: 0; }
  .figs li { display: flex; justify-content: space-between; align-items: baseline; gap: 10px; }
  .figs.invfigs li { display: grid; grid-template-columns: 1fr auto minmax(2.4em, auto); align-items: baseline; gap: 10px; }
  .k { color: var(--muted); }
  .amt { font-size: .9rem; color: var(--muted); font-variant-numeric: tabular-nums; text-align: right; white-space: nowrap; }
  .late .amt { color: var(--err); }
  .v { font-size: 1.2rem; font-variant-numeric: tabular-nums; text-align: right; }
  .late .v { color: var(--err); }
  .big { margin: 0; font-size: 1.05rem; }
  .big b { font-size: 1.7rem; color: var(--accent); font-variant-numeric: tabular-nums; }
  p { margin: 2px 0; }
  .small { font-size: .9rem; }
  .state.ok { color: var(--ok); font-weight: 600; }
  .state.warn { color: var(--warn); font-weight: 600; }
  .state.err { color: var(--err); font-weight: 600; }
  .above { position: relative; z-index: 1; }
  /* smaller windows: 2 x 2 (an odd last card takes the whole row) */
  @media (max-width: 1199px) {
    .cards { grid-template-columns: repeat(min(var(--n), 2), minmax(0, 1fr)); }
    .cards > :last-child:nth-child(odd):not(:first-child) { grid-column: 1 / -1; }
  }
  /* phone: no frames, no pies, one plain line per item */
  @media (max-width: 720px) {
    .cards { grid-template-columns: minmax(0, 1fr); gap: 0; }
    .card.dash, .card.dash.alert { display: block; border: 0; border-bottom: 1px solid var(--line-soft); border-radius: 0; background: none; box-shadow: none; padding: 8px 0; }
    .card.dash :global(svg.minipie) { display: none; }
    h2 { display: inline; margin: 0 8px 0 0; font-size: 1rem; }
    .ico { display: none; }
    .body { display: block; }
    .figs { display: inline; }
    .figs li, .figs.invfigs li { display: inline; margin-right: 12px; }
    .k, .v, .amt { display: inline; font-size: 1rem; }
    .k::after { content: ": "; }
    .amt { margin-right: 4px; }
    .big { display: inline; font-size: 1rem; }
    .big b { font-size: 1rem; }
    p.small, p.muted { display: inline; margin-right: 8px; }
  }
</style>
