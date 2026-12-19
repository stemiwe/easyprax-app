<script lang="ts">
  // Statistiken (Stefan 2026-12-07), part of the dashboard since 0.3 (the lists come from there, loaded once): per month of one year, the number of sessions and the total of the invoices.
  // Invoices count by invoice date, only final ones (no drafts).
  import type { Client, Invoice, Session } from "../lib/api";
  import { addDays, euro, today } from "../lib/format";
  import { yearOptions } from "../lib/year";
  import { term } from "../lib/state.svelte";
  import BarChart from "../lib/components/BarChart.svelte";
  import PieChart from "../lib/components/PieChart.svelte";
  import { clientFigures, num } from "../lib/clientstats";
  import { formatUnits } from "../lib/units";

  const MONTHS = ["Jän", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez"];
  let { sessions, invoices, clients }: { sessions: Session[]; invoices: Invoice[]; clients: Client[] } = $props();
  let year = $state(new Date().getFullYear());

  const perMonth = <T,>(items: T[], date: (x: T) => string, value: (x: T) => number) => {
    const out = Array(12).fill(0) as number[];
    for (const x of items) {
      const d = date(x);
      if (d.startsWith(`${year}-`)) out[Number(d.slice(5, 7)) - 1] += value(x);
    }
    return out;
  };
  const counts = $derived(perMonth(sessions, (s) => s.date, () => 1));
  const cents = $derived(perMonth(invoices.filter((i) => i.locked), (i) => i.date, (i) => Math.round(Number(i.amount) * 100)));
  // Only years with data (plus the current one) are offered (Stefan 2026-12-08).
  const years = $derived(yearOptions([...sessions.map((s) => s.date), ...invoices.filter((i) => i.locked).map((i) => i.date)]).map(Number));
  const older = $derived(years.filter((y) => y < year).sort((a, b) => b - a)[0]);
  const newer = $derived(years.filter((y) => y > year).sort((a, b) => a - b)[0]);
  // Sessions per day, the last 48 days up to today.
  const DAYS = 48;
  const dayList = $derived.by(() => {
    const end = today();
    const out: string[] = [];
    for (let i = DAYS - 1; i >= 0; i--) out.push(addDays(end, -i));
    return out;
  });
  const perDay = $derived(dayList.map((d) => sessions.filter((s) => s.date === d).length));
  const dayLabels = $derived(dayList.map((d) => `${Number(d.slice(8))}.${Number(d.slice(5, 7))}.`));
  const fig = $derived(clientFigures(clients, sessions));
  const units = (v: number | null) => (v === null ? "–" : formatUnits(Math.round(v * 100) / 100));
  const total = (xs: number[]) => xs.reduce((a, b) => a + b, 0);
  const money = (c: number) => euro((c / 100).toFixed(2));
  // Bar labels: whole euros, no thousands dot, to save space (Stefan 2026-12-08).
  const short = (c: number) => String(Math.round(c / 100));
</script>

<h2 class="stat-title">Statistiken</h2>
  <div class="grid">
    <div class="card"><h2>{term("Klient:innen")} ({fig.total})</h2>
      <PieChart title="{term("Klient:innen")}: laufend und abgeschlossen" slices={[{ label: "Laufend", value: fig.running, color: "--accent" }, { label: "Abgeschlossen", value: fig.closed, color: "--brand" }]} /></div>
    <div class="card"><h2>Kennzahlen</h2>
      <table class="figures"><tbody>
        <tr><td>Einheiten pro {term("Klient:in")} (Ø)</td><td class="num">{units(fig.avgUnits)}</td></tr>
        <tr><td>Einheiten bei abgeschlossenen {term("Klient:innen")} (Ø)</td><td class="num">{units(fig.avgUnitsClosed)}</td></tr>
        <tr><td>Sitzungen pro {term("Klient:in")} (Ø)</td><td class="num">{num(fig.avgSessions)}</td></tr>
        <tr><td>Abstand zwischen Sitzungen (Ø, bei mehr als 5 Sitzungen)</td><td class="num">{fig.avgGapDays === null ? "–" : `alle ${num(fig.avgGapDays)} Tage`}</td></tr>
        <tr><td>Sitzungen pro Monat (Ø, bei mehr als 5 Sitzungen)</td><td class="num">{num(fig.perMonth)}</td></tr>
        <tr><td>Dauer abgeschlossener Therapien (Median)</td><td class="num">{fig.medianMonthsClosed === null ? "–" : `${num(fig.medianMonthsClosed)} Monate`}</td></tr>
      </tbody></table>
      <ul class="muted">
        <li>Häufigkeit: erste bis letzte Sitzung, geteilt durch die Zahl der Abstände.</li>
        <li>Berücksichtigt: {fig.frequencyClients} {term("Klient:innen")} mit mehr als 5 Sitzungen.</li>
        <li>Therapiedauer: erste bis letzte Sitzung.</li>
      </ul></div>
  </div>
  <div class="card"><h2>Sitzungen pro Tag, letzte {DAYS} Tage ({total(perDay)})</h2><BarChart values={perDay} labels={dayLabels} title="Sitzungen pro Tag, letzte {DAYS} Tage" labelEvery={4} width={1440} /></div>
  <p>
    {#if older !== undefined}<button type="button" class="link" onclick={() => (year = older)}>← {older}</button> · {/if}<strong>{year}</strong>{#if newer !== undefined} · <button type="button" class="link" onclick={() => (year = newer)}>{newer} →</button>{/if}
  </p>
  <div class="grid">
    <div class="card"><h2>Sitzungen pro Monat ({total(counts)})</h2><BarChart values={counts} labels={MONTHS} title="Sitzungen pro Monat {year}" /></div>
    <div class="card"><h2>Rechnungsbetrag pro Monat ({money(total(cents))})</h2><BarChart values={cents} labels={MONTHS} title="Rechnungsbetrag pro Monat {year}" format={short} />
      <p class="muted">Abgeschlossene Rechnungen nach Rechnungsdatum, in Euro.</p></div>
  </div>
