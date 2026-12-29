<script lang="ts">
  // Einstellungen -> Finanzen: booking categories, Austrian mileage rates (Kilometergeld), and per-diem rules (Taggeld).
  import type { BookingCategory, MileageRate } from "../../lib/api";
  import { ask } from "../../lib/confirm.svelte";
  import { formatMoney, parseMoney, today } from "../../lib/format";
  import { app, errorText, list, loadPractice, remove, save, toast } from "../../lib/state.svelte";
  import Field from "../../lib/components/Field.svelte";
  import Hint from "../../lib/components/Hint.svelte";
  import Icon from "../../lib/components/Icon.svelte";

  interface CatRow { id: string; name: string; was: string }
  interface RateRow { id: string; valid_from: string; rate: string; was: string }

  const p = app.practice!;
  const formatTenths = (t: number) => (t % 10 === 0 ? String(t / 10) : (t / 10).toFixed(1).replace(".", ","));
  function parseHoursTenths(input: string): number | null {
    const s = input.trim().replace(",", ".");
    if (!s) return 0;
    if (!/^\d+(\.\d)?$/.test(s)) return null;
    const tenths = Math.round(Number(s) * 10);
    return tenths >= 0 && tenths <= 240 ? tenths : null;
  }

  let loading = $state(true);
  let busy = $state("");
  let error = $state("");
  let financeActive = $state(!!p.finance_active);

  // Booking categories
  let cats = $state<CatRow[]>([]);
  let freshCat = $state("");

  // Mileage rates
  let rates = $state<RateRow[]>([]);
  let freshDate = $state(today());
  let freshRate = $state("0,50");

  // Austrian Taggeld rules on Practice
  let perDiemRate = $state(formatMoney(p.per_diem_rate ?? "30.00"));
  let perDiemMinHours = $state(formatTenths(p.per_diem_min_hours ?? 30));
  let perDiemParts = $state<number | null>(p.per_diem_parts ?? 12);
  let tdErrors = $state<Record<string, string>>({});

  async function loadAll(): Promise<void> {
    try {
      const [cList, rList] = await Promise.all([list("booking_category"), list("mileage_rate")]);
      cats = cList.map((c: BookingCategory) => ({ id: c.id, name: c.name, was: JSON.stringify([c.name, c.position]) }));
      rates = rList.map((r: MileageRate) => {
        const rate = formatMoney(r.rate);
        return { id: r.id, valid_from: r.valid_from, rate, was: JSON.stringify([r.valid_from, rate]) };
      });
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }
  void loadAll();

  function moveCat(i: number, step: number): void {
    const j = i + step;
    if (j < 0 || j >= cats.length) return;
    [cats[i], cats[j]] = [cats[j], cats[i]];
  }

  async function run(tag: string, fn: () => Promise<void>, done: string): Promise<void> {
    if (busy) return;
    busy = tag; error = "";
    try {
      await fn();
      toast(done);
    } catch (e) {
      error = errorText(e);
    }
    await loadAll();
    busy = "";
  }

  async function saveFinanceActive(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    busy = "module"; error = "";
    try {
      await save("practice", { finance_active: financeActive });
      await loadPractice();
      toast("Finanzeinstellungen gespeichert.");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = "";
    }
  }

  const saveCategories = () => run("cats", async () => {
    if (cats.some((c) => !c.name.trim())) throw { code: "invalid", message: "Jede Kategorie braucht einen Namen." };
    for (const [i, c] of cats.entries()) {
      const sig = JSON.stringify([c.name.trim(), i + 1]);
      if (sig !== c.was) await save("booking_category", { name: c.name.trim(), position: i + 1 }, c.id);
    }
  }, "Buchungskategorien gespeichert.");

  const addCategory = (ev: SubmitEvent) => {
    ev.preventDefault();
    if (!freshCat.trim()) return;
    void run("add-cat", async () => {
      await save("booking_category", { name: freshCat.trim(), position: cats.length + 1 });
      freshCat = "";
    }, "Kategorie angelegt.");
  };

  async function delCategory(c: CatRow): Promise<void> {
    if (!(await ask(`Buchungskategorie „${c.name}“ löschen?`, "Löschen", true))) return;
    await run("del-cat", async () => { await remove("booking_category", c.id); }, "Kategorie gelöscht.");
  }

  const saveRates = () => run("rates", async () => {
    for (const r of rates) {
      const m = parseMoney(r.rate);
      if (!r.valid_from) throw { code: "invalid", message: "Jeder Kilometergeld-Satz braucht ein Datum („Gültig ab“)." };
      if (m === null || m.startsWith("-") || Number(m) > 100) throw { code: "invalid", message: "Kilometergeld-Satz: bitte einen Betrag zwischen 0,00 und 100,00 € eingeben." };
      const sig = JSON.stringify([r.valid_from, formatMoney(m)]);
      if (sig !== r.was) await save("mileage_rate", { valid_from: r.valid_from, rate: m }, r.id);
    }
  }, "Kilometergeld-Sätze gespeichert.");

  const addRate = (ev: SubmitEvent) => {
    ev.preventDefault();
    void run("add-rate", async () => {
      const m = parseMoney(freshRate);
      if (!freshDate) throw { code: "invalid", message: "Bitte ein Datum („Gültig ab“) eingeben." };
      if (m === null || m.startsWith("-") || Number(m) > 100) throw { code: "invalid", message: "Kilometergeld-Satz: bitte einen Betrag zwischen 0,00 und 100,00 € eingeben." };
      await save("mileage_rate", { valid_from: freshDate, rate: m });
      freshDate = today();
      freshRate = "0,50";
    }, "Kilometergeld-Satz angelegt.");
  };

  async function delRate(r: RateRow): Promise<void> {
    if (!(await ask(`Kilometergeld-Satz ab ${r.valid_from} (${r.rate} €/km) löschen?`, "Löschen", true))) return;
    await run("del-rate", async () => { await remove("mileage_rate", r.id); }, "Kilometergeld-Satz gelöscht.");
  }

  async function savePerDiem(ev: SubmitEvent): Promise<void> {
    ev.preventDefault();
    if (busy) return;
    const e: Record<string, string> = {};
    const rate = parseMoney(perDiemRate || "0");
    if (rate === null || rate.startsWith("-")) e.per_diem_rate = "Bitte einen Betrag ab 0,00 € eingeben.";
    const minH = parseHoursTenths(perDiemMinHours);
    if (minH === null) e.per_diem_min_hours = "Bitte 0 bis 24 Stunden eingeben (höchstens eine Nachkommastelle).";
    const parts = perDiemParts;
    if (parts === null || !Number.isInteger(parts) || parts < 1 || parts > 24) e.per_diem_parts = "Bitte eine ganze Zahl von 1 bis 24 eingeben.";
    tdErrors = e;
    if (Object.keys(e).length) { error = "Bitte die markierten Felder prüfen."; return; }
    busy = "perdiem"; error = "";
    try {
      await save("practice", { per_diem_rate: rate!, per_diem_min_hours: minH!, per_diem_parts: parts! });
      await loadPractice();
      perDiemRate = formatMoney(rate!);
      perDiemMinHours = formatTenths(minH!);
      toast("Taggeld-Regeln gespeichert.");
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = "";
    }
  }
</script>

<ul class="explain muted">
  <li>Eingeschaltet erscheint „Finanzen“ im Hauptmenü (Buchungen, Wiederkehrend, Fahrtenbuch, Taggeld, USt-Übersicht, Bankimport und Excel-Export). Ausschalten blendet nur aus; Erfasstes bleibt gespeichert.</li>
  <li>Kategorien strukturieren Ausgaben und Zusatzeinnahmen im Bereich Finanzen und im Excel-Export.</li>
  <li>Kilometergeld-Sätze gelten jeweils ab ihrem Stichtag für alle Fahrten ab diesem Datum.</li>
  <li>Taggeld-Regeln berechnen das österreichische Taggeld (§ 26 Z 4 EStG) beim Speichern jeder Fahrt.</li>
</ul>
{#if error}<p class="msg error" role="alert">{error}</p>{/if}

<form class="card form" onsubmit={saveFinanceActive} novalidate>
  <fieldset><legend>Finanzen</legend>
    <Field label="Finanzen verwenden" check>
      <input id="fin-active" type="checkbox" bind:checked={financeActive}>
    </Field>
  </fieldset>
  <div class="actions"><button class="btn" class:busy={busy === "module"} disabled={!!busy}>Speichern</button></div>
</form>

{#if loading}
  <p class="muted busy">Wird geladen</p>
{:else}
  <div class="card form scroll">
    <fieldset><legend>Buchungskategorien</legend>
      {#if cats.length}
        <table class="fieldset">
          <thead><tr><th>Name</th><th>Reihenfolge</th><th>Aktionen</th></tr></thead>
          <tbody>
            {#each cats as c, i (c.id)}
              <tr>
                <td><input type="text" bind:value={c.name} maxlength="100" autocomplete="off" aria-label="Kategoriename"></td>
                <td><span class="acts">
                  <button type="button" class="btn small secondary" disabled={i === 0 || !!busy} aria-label="nach oben" title="Nach oben" onclick={() => moveCat(i, -1)}>↑</button>
                  <button type="button" class="btn small secondary" disabled={i === cats.length - 1 || !!busy} aria-label="nach unten" title="Nach unten" onclick={() => moveCat(i, 1)}>↓</button>
                </span></td>
                <td class="rowacts">
                  <button type="button" class="act" disabled={!!busy} title="löschen" aria-label="Kategorie {c.name} löschen" onclick={() => delCategory(c)}><Icon name="trash" /></button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <p class="muted">Noch keine Kategorien angelegt.</p>
      {/if}
      <div class="actions gap">
        <button type="button" class="btn" class:busy={busy === "cats"} disabled={!!busy || !cats.length} onclick={saveCategories}>Kategorien speichern</button>
      </div>
      <form class="add-row" onsubmit={addCategory}>
        <div class="field"><label for="cat-new">Neue Kategorie</label><input id="cat-new" type="text" bind:value={freshCat} maxlength="100" autocomplete="off" placeholder="z. B. Fachliteratur"></div>
        <div class="actions"><button class="btn secondary" class:busy={busy === "add-cat"} disabled={!!busy || !freshCat.trim()}>Hinzufügen</button></div>
      </form>
    </fieldset>
  </div>

  <div class="card form scroll">
    <fieldset><legend>Kilometergeld-Sätze</legend>
      {#if rates.length}
        <table class="fieldset">
          <thead><tr><th>Gültig ab</th><th class="num">Satz (€/km)</th><th>Aktionen</th></tr></thead>
          <tbody>
            {#each rates as r (r.id)}
              <tr>
                <td><input type="date" bind:value={r.valid_from} aria-label="Gültig ab"></td>
                <td><input type="text" class="num" inputmode="decimal" bind:value={r.rate} autocomplete="off" aria-label="Satz in Euro pro Kilometer"
                  onblur={() => { const m = parseMoney(r.rate); if (m) r.rate = formatMoney(m); }}></td>
                <td class="rowacts">
                  <button type="button" class="act" disabled={!!busy} title="löschen" aria-label="Satz ab {r.valid_from} löschen" onclick={() => delRate(r)}><Icon name="trash" /></button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <p class="muted">Noch keine Kilometergeld-Sätze angelegt.</p>
      {/if}
      <div class="actions gap">
        <button type="button" class="btn" class:busy={busy === "rates"} disabled={!!busy || !rates.length} onclick={saveRates}>Sätze speichern</button>
      </div>
      <form class="add-row" onsubmit={addRate}>
        <div class="inline-fields">
          <div class="field"><label for="mr-date">Gültig ab</label><input id="mr-date" type="date" bind:value={freshDate} required></div>
          <div class="field"><label for="mr-rate">Satz (€/km)</label><input id="mr-rate" class="num" type="text" inputmode="decimal" bind:value={freshRate} autocomplete="off" required
            onblur={() => { const m = parseMoney(freshRate); if (m) freshRate = formatMoney(m); }}></div>
        </div>
        <div class="actions"><button class="btn secondary" class:busy={busy === "add-rate"} disabled={!!busy || !freshDate || !freshRate.trim()}>Hinzufügen</button></div>
      </form>
    </fieldset>
  </div>

  <form class="card form" onsubmit={savePerDiem} novalidate>
    <fieldset><legend>Taggeld-Regeln (Österreich)</legend>
      <Hint><ul>
        <li>Standard in Österreich (§ 26 Z 4 EStG): 30,00 € pro 24 Stunden, ab über 3 Stunden 1/12 je angefangener Stunde.</li>
        <li>0,00 € deaktiviert die automatische Taggeld-Berechnung.</li>
        <li>Änderungen gelten für neu gespeicherte Fahrten.</li>
      </ul></Hint>
      <div class="inline-fields">
        <Field label="Voller Tagessatz (€)" id="td-rate" error={tdErrors.per_diem_rate} help="0,00 = kein Taggeld.">
          <input id="td-rate" class="num" type="text" inputmode="decimal" bind:value={perDiemRate} autocomplete="off"
            onblur={() => { const m = parseMoney(perDiemRate || "0"); if (m) perDiemRate = formatMoney(m); }}></Field>
        <Field label="Mindestdauer (Stunden)" id="td-min" error={tdErrors.per_diem_min_hours} help="Erst über dieser Dauer gibt es Taggeld (Standard 3).">
          <input id="td-min" class="num" type="text" inputmode="decimal" bind:value={perDiemMinHours} autocomplete="off"
            onblur={() => { const t = parseHoursTenths(perDiemMinHours); if (t !== null) perDiemMinHours = formatTenths(t); }}></Field>
        <Field label="Teile pro Tag" id="td-parts" error={tdErrors.per_diem_parts} help="Zwölftelregelung: 12 (Bereich 1–24).">
          <input id="td-parts" class="num" type="number" min="1" max="24" step="1" inputmode="numeric" bind:value={perDiemParts}></Field>
      </div>
    </fieldset>
    <div class="actions"><button class="btn" class:busy={busy === "perdiem"} disabled={!!busy}>Taggeld-Regeln speichern</button></div>
  </form>
{/if}

<style>
  .add-row { margin-top: 14px; padding-top: 12px; border-top: 1px solid var(--line-soft); }
</style>
