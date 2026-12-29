<script lang="ts">
  import { onMount } from "svelte";
  import Nav from "../lib/components/Nav.svelte";
  import Tour from "../lib/components/Tour.svelte";
  import { startIfDue } from "../lib/tour.svelte";
  import { route } from "../lib/router.svelte";
  import { app, clearToastsOnNav, errorText, loadPractice, refreshSync } from "../lib/state.svelte";
  import Dashboard from "./Dashboard.svelte";
  import Calendar from "./Calendar.svelte";
  import ClientList from "./ClientList.svelte";
  import ClientDetail from "./ClientDetail.svelte";
  import ClientForm from "./ClientForm.svelte";
  import Waitlist from "./Waitlist.svelte";
  import ClientGroups from "./ClientGroups.svelte";
  import Finance from "./Finance.svelte";
  import SessionList from "./SessionList.svelte";
  import SessionDetail from "./SessionDetail.svelte";
  import SessionForm from "./SessionForm.svelte";
  import InvoiceList from "./InvoiceList.svelte";
  import InvoiceDetail from "./InvoiceDetail.svelte";
  import InvoiceForm from "./InvoiceForm.svelte";
  import PaymentImport from "./PaymentImport.svelte";
  import SupervisionList from "./SupervisionList.svelte";
  import SupervisionForm from "./SupervisionForm.svelte";
  import TrainingList from "./TrainingList.svelte";
  import TrainingForm from "./TrainingForm.svelte";
  import Settings from "./Settings.svelte";
  import Help from "./Help.svelte";
  import { go } from "../lib/router.svelte";

  let error = $state("");
  const p = $derived(route.parts);
  // A new page (not just a new key of the same hash) gets fresh components, so no data of the last one stays.
  const pageKey = $derived(`${p.join("/")}?${route.query.toString()}`);

  onMount(() => {
    loadPractice().catch((e) => (error = errorText(e)));
    void refreshSync();
    const timer = setInterval(refreshSync, 15000);
    return () => clearInterval(timer);
  });
  $effect(() => { if (app.practice) startIfDue(); });
  $effect(() => { void pageKey; clearToastsOnNav(); window.scrollTo(0, 0); });
  // Old addresses lead to the new place: System (2026-12-07), the settings on the list pages (two-level Einstellungen,
  // 2026-12-14). The statistics are part of the dashboard (0.3).
  const MOVED: Record<string, string> = {
    "system/geraete": "/einstellungen/geraete", "system/sync": "/einstellungen/geraete", "system/sicherheit": "/einstellungen/sicherheit",
    "system/protokoll": "/einstellungen/versand", "system/import": "/einstellungen/import", "system/ueber": "/einstellungen/ueber", system: "/einstellungen/geraete",
    "einstellungen/vorlagen": "/einstellungen/rechnungen/vorlagen", "einstellungen/sitzungsfelder": "/einstellungen/sitzungen",
    "einstellungen/sitzungsarten": "/einstellungen/sitzungen/arten", "einstellungen/diktat": "/einstellungen/sitzungen/diktat",
    "klienten/einstellungen": "/einstellungen/praxis", "einstellungen/klienten": "/einstellungen/praxis", "einstellungen/sitzungen/liste": "/einstellungen/oberflaeche", "einstellungen/rechnungen/liste": "/einstellungen/oberflaeche", "rechnungen/einstellungen/praxis": "/einstellungen/praxis",
  };
  function moved(path: string): string | undefined {
    if (MOVED[path]) return MOVED[path];
    const m = /^(sitzungen|rechnungen)\/einstellungen(?:\/(.+))?$/.exec(path);
    return m ? `/einstellungen/${m[1]}${m[2] ? `/${m[2]}` : ""}` : undefined;
  }
  const target = $derived(moved(p.join("/")));
  $effect(() => { if (target) go(target, true); });
</script>

<Nav />
<Tour />
<main id="inhalt">
  {#if error}<p class="msg error" role="alert">{error}</p>{/if}
  {#if app.practice}
    {#key pageKey}
      {#if target}<p class="muted busy">Wird geladen</p>
      {:else if !p[0]}<Dashboard />
      {:else if p[0] === "klienten"}
        {#if !p[1]}<ClientList />
        {:else if p[1] === "neu"}<ClientForm />
        {:else if p[2] === "bearbeiten"}<ClientForm id={p[1]} />
        {:else}<ClientDetail id={p[1]} />{/if}
      {:else if p[0] === "warteliste"}<Waitlist />
      {:else if p[0] === "gruppen"}<ClientGroups />
      {:else if p[0] === "kalender"}
        <Calendar tab={p[1] === "video" || p[1] === "videolinks" ? "video" : "termine"} />
      {:else if p[0] === "sitzungen"}
        {#if !p[1]}<SessionList />
        {:else if p[1] === "neu"}<SessionForm clientId={route.query.get("klient") ?? ""} initialDate={route.query.get("datum") ?? ""} initialMinutes={Number(route.query.get("dauer") ?? "") || 0} appointmentId={route.query.get("termin") ?? ""} />
        {:else if p[2] === "bearbeiten"}<SessionForm id={p[1]} />
        {:else}<SessionDetail id={p[1]} />{/if}
      {:else if p[0] === "rechnungen"}
        {#if !p[1] || p[1] === "entwuerfe" || p[1] === "ueberfaellig"}<InvoiceList tab={p[1] ?? "liste"} />
        {:else if p[1] === "zahlungen"}<PaymentImport />
        {:else if p[1] === "neu"}<InvoiceForm clientId={route.query.get("klient") ?? ""} />
        {:else if p[2] === "bearbeiten"}<InvoiceForm id={p[1]} />
        {:else}<InvoiceDetail id={p[1]} />{/if}
      {:else if p[0] === "finanzen"}<Finance sub={p[1] ?? "uebersicht"} />
      {:else if p[0] === "supervisionen"}
        {#if !p[1]}<SupervisionList />
        {:else if p[1] === "neu"}<SupervisionForm sessionId={route.query.get("sitzung") ?? ""} />
        {:else}<SupervisionForm id={p[1]} sessionId={route.query.get("sitzung") ?? ""} />{/if}
      {:else if p[0] === "ausbildungen"}
        {#if !p[1]}<TrainingList />
        {:else if p[1] === "neu"}<TrainingForm />
        {:else}<TrainingForm id={p[1]} />{/if}
      {:else if p[0] === "hilfe"}<Help />
      {:else if p[0] === "einstellungen"}<Settings parts={p.slice(1)} />
      {:else if p[0] === "system"}<p class="muted busy">Wird geladen</p>
      {:else}<h1>Nicht gefunden</h1><p><a href="#/">Zum Dashboard</a></p>{/if}
    {/key}
  {:else if !error}
    <p class="muted busy">Wird geladen</p>
  {/if}
</main>
