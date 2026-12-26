<script lang="ts">
  // Einstellungen in two levels (Stefan 2026-12-14): Allgemein / Sitzungen / Rechnungen, each with its own tabs.
  // The gears on the list pages lead to their group. Addresses: /einstellungen/<tab> (Allgemein),
  // /einstellungen/sitzungen[/<tab>], /einstellungen/rechnungen[/<tab>].
  import { href } from "../lib/router.svelte";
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
  import SupervisionSettings from "./settings/Supervision.svelte";
  import TrainingSettings from "./settings/Training.svelte";

  let { parts = [] }: { parts?: string[] } = $props();

  type Group = "allgemein" | "sitzungen" | "rechnungen" | "supervisionen" | "ausbildungen";
  const group = $derived<Group>(parts[0] === "sitzungen" || parts[0] === "rechnungen" || parts[0] === "supervisionen" || parts[0] === "ausbildungen" ? parts[0] : "allgemein");
  const GROUPS: [Group, string, string][] = [["allgemein", "Allgemein", "/einstellungen"], ["sitzungen", "Sitzungen", "/einstellungen/sitzungen"], ["rechnungen", "Rechnungen", "/einstellungen/rechnungen"],
    ["supervisionen", "Supervisionen", "/einstellungen/supervisionen"], ["ausbildungen", "Ausbildungen", "/einstellungen/ausbildungen"]];
  const TABS = $derived<Record<Group, [string, string][]>>({
    allgemein: [["praxis", "Praxis"], ["versand", "E-Mail"], ["geraete", "Geräte und Synchronisierung"], ["sicherheit", "Sicherheit"],
      ["import", "Datenimport"], ["export", "Export & Sicherung"], ["loeschen", "Daten löschen"], ["oberflaeche", "Oberfläche"], ["ueber", "Über"]],
    sitzungen: [["felder", "Sitzungsfelder"], ["arten", "Dienstleistungen"], ["dauer", "Sitzungsdauer"], ["diktat", "Diktat"]],
    rechnungen: [["rechnungen", "Rechnungen"], ["vorlagen", "E-Mail-Vorlagen"]],
    supervisionen: [["modul", "Supervisionen"]], ausbildungen: [["modul", "Ausbildungen"]],
  });
  const tab = $derived(group === "allgemein" ? (parts[0] ?? "praxis") : (parts[1] ?? TABS[group][0][0]));
  function tabHref(g: Group, key: string): string {
    if (g === "allgemein") return `/einstellungen/${key}`;
    return key === TABS[g][0][0] ? `/einstellungen/${g}` : `/einstellungen/${g}/${key}`;
  }
</script>

<h1>Einstellungen</h1>
<div class="tabs groups" role="navigation" aria-label="Bereiche der Einstellungen">
  {#each GROUPS as [key, label, to] (key)}<a href={href(to)} class:active={group === key} aria-current={group === key ? "page" : undefined}>{label}</a>{/each}
</div>
{#if TABS[group].length > 1}<div class="tabs sub">
  {#each TABS[group] as [key, label] (key)}<a href={href(tabHref(group, key))} class:active={tab === key}>{label}</a>{/each}
</div>{/if}
{#if group === "sitzungen"}<SessionSettings {tab} />
{:else if group === "rechnungen"}<InvoiceSettings {tab} />
{:else if group === "supervisionen"}<SupervisionSettings />
{:else if group === "ausbildungen"}<TrainingSettings />
{:else if tab === "versand"}<Mail /><div class="sep"></div><MailLogPage />
{:else if tab === "geraete"}<Sync /><div class="sep"></div><Devices />
{:else if tab === "sicherheit"}<Security />
{:else if tab === "import"}<Import />
{:else if tab === "export"}<ExportBackup />
{:else if tab === "loeschen"}<DeleteData />
{:else if tab === "oberflaeche"}<Appearance />
{:else if tab === "ueber"}<About />
{:else}<Practice />{/if}
