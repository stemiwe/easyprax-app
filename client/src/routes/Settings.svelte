<script lang="ts">
  // Einstellungen in two levels (Stefan 2026-12-14): Allgemein / Sitzungen / Rechnungen, each with its own tabs.
  // The gears on the list pages lead to their group. Addresses: /einstellungen/<tab> (Allgemein),
  // /einstellungen/sitzungen[/<tab>], /einstellungen/rechnungen[/<tab>].
  import { go, href } from "../lib/router.svelte";
  import { searchSettings } from "../lib/settings-search";
  import Practice from "./settings/Practice.svelte";
  import Mail from "./settings/Mail.svelte";
  import SessionSettings from "./settings/SessionSettings.svelte";
  import InvoiceSettings from "./settings/InvoiceSettings.svelte";
  import Devices from "./system/Devices.svelte";
  import Sync from "./system/Sync.svelte";
  import Security from "./system/Security.svelte";
  import MailLogPage from "./system/MailLogPage.svelte";
  import About from "./system/About.svelte";
  import Import from "./system/Import.svelte";
  import ExportBackup from "./system/ExportBackup.svelte";
  import DeleteData from "./system/DeleteData.svelte";
  import Appearance from "./settings/Appearance.svelte";
  import CalendarSettings from "./settings/CalendarSettings.svelte";
  import SupervisionSettings from "./settings/Supervision.svelte";
  import TrainingSettings from "./settings/Training.svelte";
  import FinanceSettings from "./settings/FinanceSettings.svelte";
  import ReportsSettings from "./settings/ReportsSettings.svelte";
  import ClientFieldsSettings from "./settings/ClientFieldsSettings.svelte";

  let { parts = [] }: { parts?: string[] } = $props();
  let search = $state("");
  const hits = $derived(searchSettings(search));

  type Group = "allgemein" | "sitzungen" | "rechnungen" | "kalender" | "finanzen" | "berichte" | "supervisionen" | "ausbildungen";
  const group = $derived<Group>(
    parts[0] === "sitzungen" || parts[0] === "rechnungen" || parts[0] === "kalender" || parts[0] === "finanzen" || parts[0] === "berichte" || parts[0] === "supervisionen" || parts[0] === "ausbildungen"
      ? parts[0]
      : "allgemein",
  );
  const GROUPS: [Group, string, string][] = [
    ["allgemein", "Allgemein", "/einstellungen"],
    ["sitzungen", "Sitzungen", "/einstellungen/sitzungen"],
    ["rechnungen", "Rechnungen", "/einstellungen/rechnungen"],
    ["kalender", "Kalender", "/einstellungen/kalender"],
    ["finanzen", "Finanzen", "/einstellungen/finanzen"],
    ["berichte", "Berichte & Anträge", "/einstellungen/berichte"],
    ["supervisionen", "Supervisionen", "/einstellungen/supervisionen"],
    ["ausbildungen", "Ausbildungen", "/einstellungen/ausbildungen"],
  ];
  const TABS = $derived<Record<Group, [string, string][]>>({
    allgemein: [
      ["praxis", "Praxis"], ["klientenfelder", "Zusatzfelder"], ["versand", "E-Mail"], ["geraete", "Geräte und Synchronisierung"], ["sicherheit", "Sicherheit"],
      ["import", "Datenimport"], ["export", "Export & Sicherung"], ["loeschen", "Daten löschen"], ["oberflaeche", "Oberfläche"], ["ueber", "Über"],
    ],
    sitzungen: [["felder", "Sitzungsfelder"], ["arten", "Dienstleistungen"], ["dauer", "Sitzungsdauer"], ["diktat", "Diktat"]],
    rechnungen: [["rechnungen", "Rechnungen"], ["zahlungserinnerungen", "Zahlungserinnerungen"], ["vorlagen", "E-Mail-Vorlagen"]],
    kalender: [["kalender", "Kalender"]],
    finanzen: [["finanzen", "Finanzen"]],
    berichte: [["berichte", "Berichte & Anträge"]],
    supervisionen: [["modul", "Supervisionen"]],
    ausbildungen: [["modul", "Ausbildungen"]],
  });
  const tab = $derived(group === "allgemein" ? (parts[0] ?? "praxis") : (parts[1] ?? TABS[group][0][0]));
  function tabHref(g: Group, key: string): string {
    if (g === "allgemein") return `/einstellungen/${key}`;
    return key === TABS[g][0][0] ? `/einstellungen/${g}` : `/einstellungen/${g}/${key}`;
  }
  function openHit(path: string): void {
    search = "";
    go(path);
  }
</script>

<div class="settings-head">
  <h1>Einstellungen</h1>
  <div class="settings-search" role="search">
    <input
      type="search"
      bind:value={search}
      placeholder="Einstellungen durchsuchen …"
      aria-label="Einstellungen durchsuchen"
      autocomplete="off"
      onkeydown={(e) => { if (e.key === "Enter" && hits.length) { e.preventDefault(); openHit(hits[0].path); } else if (e.key === "Escape") search = ""; }}
    />
    {#if search.trim()}
      <div class="search-results" role="region" aria-label="Suchergebnisse Einstellungen">
        {#each hits as hit (hit.path)}
          <button type="button" class="search-hit" onclick={() => openHit(hit.path)}>
            <strong>{hit.section}</strong>
            <span class="muted">{hit.title}</span>
          </button>
        {:else}
          <p class="muted search-empty">Keine passende Einstellung gefunden.</p>
        {/each}
      </div>
    {/if}
  </div>
</div>
<div class="tabs groups" role="navigation" aria-label="Bereiche der Einstellungen">
  {#each GROUPS as [key, label, to] (key)}<a href={href(to)} class:active={group === key} aria-current={group === key ? "page" : undefined}>{label}</a>{/each}
</div>
{#if TABS[group].length > 1}<div class="tabs sub">
  {#each TABS[group] as [key, label] (key)}<a href={href(tabHref(group, key))} class:active={tab === key}>{label}</a>{/each}
</div>{/if}
{#if group === "sitzungen"}<SessionSettings {tab} />
{:else if group === "rechnungen"}<InvoiceSettings {tab} />
{:else if group === "kalender"}<CalendarSettings />
{:else if group === "finanzen"}<FinanceSettings />
{:else if group === "berichte"}<ReportsSettings />
{:else if group === "supervisionen"}<SupervisionSettings />
{:else if group === "ausbildungen"}<TrainingSettings />
{:else if tab === "klientenfelder"}<ClientFieldsSettings />
{:else if tab === "versand"}<Mail /><div class="sep"></div><MailLogPage />
{:else if tab === "geraete"}<Sync /><div class="sep"></div><Devices />
{:else if tab === "sicherheit"}<Security />
{:else if tab === "import"}<Import />
{:else if tab === "export"}<ExportBackup />
{:else if tab === "loeschen"}<DeleteData />
{:else if tab === "oberflaeche"}<Appearance />
{:else if tab === "ueber"}<About />
{:else}<Practice />{/if}

<style>
  .settings-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px 16px; margin-bottom: 8px; }
  .settings-head h1 { margin-bottom: 6px; }
  .settings-search { position: relative; flex: 1 1 260px; max-width: 380px; }
  .settings-search input { width: 100%; padding: 7px 12px; border: 2px solid color-mix(in srgb, var(--accent) 55%, var(--line)); border-radius: 8px; background: var(--card); color: var(--text); }
  .search-results { position: absolute; z-index: 30; top: calc(100% + 4px); left: 0; right: 0; max-height: 360px; overflow-y: auto; background: var(--card); border: 1px solid var(--line); border-radius: 8px; box-shadow: 0 6px 20px rgba(0, 0, 0, .18); padding: 4px; display: flex; flex-direction: column; gap: 2px; }
  .search-hit { display: flex; flex-direction: column; align-items: flex-start; gap: 1px; width: 100%; text-align: left; background: none; border: 0; border-radius: 6px; padding: 8px 10px; cursor: pointer; color: var(--text); }
  .search-hit:hover, .search-hit:focus-visible { background: var(--soft); }
  .search-hit strong { font-size: .92rem; color: var(--accent); }
  .search-hit span { font-size: .84rem; }
  .search-empty { margin: 0; padding: 8px 10px; font-size: .9rem; }
</style>
