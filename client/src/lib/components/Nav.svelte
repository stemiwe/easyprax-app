<script lang="ts">
  import logo from "../../assets/logo.svg";
  import { call } from "../api";
  import { demo } from "../env";
  import { assignKeys, hint, hotkeyOf, splitLabel } from "../hotkeys";
  import { back, href, nav, route } from "../router.svelte";
  import { app, setAppState, term } from "../state.svelte";
  import Icon, { type IconName } from "./Icon.svelte";

  let open = $state(false);
  const section = $derived(route.parts[0] ?? "");
  const activeSection = $derived(section === "warteliste" || section === "gruppen" ? "klienten" : section);
  const tabs = $derived<[string, string, IconName][]>([
    ["", "Dashboard", "dashboard"], ["klienten", term("Klient:innen"), "users"],
    ...(app.practice?.calendar_active ? [["kalender", "Kalender", "calendar"] as [string, string, IconName]] : []),
    ["sitzungen", "Sitzungen", "sessions"],
    ["rechnungen", "Rechnungen", "money"],
    // Optional modules (Einstellungen → Finanzen / Supervisionen / Ausbildungen), right after Rechnungen.
    ...(app.practice?.finance_active ? [["finanzen", "Finanzen", "finance"] as [string, string, IconName]] : []),
    ...(app.practice?.supervision_active ? [["supervisionen", "Supervisionen", "supervision"] as [string, string, IconName]] : []),
    ...(app.practice?.training_active ? [["ausbildungen", "Ausbildungen", "training"] as [string, string, IconName]] : []),
    ["einstellungen", "Einstellungen", "gear"], ["hilfe", "Hilfe", "help"],
  ]);
  // Hotkey letter per tab (index into the label): the fixed items get their first letters first, so optional items
  // that may be added (Kalender, Finanzen, Supervisionen, Ausbildungen) only take what is left, wherever they sit in the list.
  const FIXED = new Set(["", "klienten", "sitzungen", "rechnungen", "einstellungen", "hilfe"]);
  const letters = $derived.by(() => {
    const order = tabs.map((_, i) => i).sort((a, b) => Number(!FIXED.has(tabs[a][0])) - Number(!FIXED.has(tabs[b][0])) || a - b);
    const found = assignKeys(order.map((i) => tabs[i][1]));
    const out = tabs.map(() => -1);
    order.forEach((tab, n) => (out[tab] = found[n]));
    return out;
  });
  const SYNC: Record<string, string> = { off: "Sync aus", idle: "Synchronisiert", syncing: "Synchronisiert gerade", offline: "Offline", error: "Sync-Fehler" };

  $effect(() => { void route.key; open = false; });

  // Alt + ← goes back, as in a browser (the app window has no browser keys of its own).
  // Alt + letter / F1 open a main page: a click on the menu item itself, so a page with unsaved input reacts exactly
  // as it does for the mouse. Works in input fields; not with Ctrl/Meta (AltGr) or while a modal dialog is open.
  function key(e: KeyboardEvent): void {
    if (e.altKey && e.key === "ArrowLeft" && !e.ctrlKey && !e.metaKey && !e.shiftKey) { e.preventDefault(); back(); return; }
    const hot = hotkeyOf(e, !!document.querySelector("dialog:modal"));
    if (!hot) return;
    const i = hot === "F1" ? tabs.findIndex((t) => t[0] === "hilfe") : tabs.findIndex((t, n) => letters[n] >= 0 && [...t[1]][letters[n]].toLowerCase() === hot);
    if (i < 0) return;
    e.preventDefault();
    document.querySelector<HTMLAnchorElement>(`.maintabs a[data-route="${tabs[i][0]}"]`)?.click();
  }

  async function lock(): Promise<void> {
    try { setAppState(await call("lock", {})); } catch { /* the next poll shows the real stage */ }
  }
</script>

<svelte:window onkeydown={key} />
<nav class="main" aria-label="Hauptmenü">
  <a href={href("/")} class="brand" title="easyPrax: Dashboard" aria-label="easyPrax: Dashboard"><img src={logo} alt="" width="26" height="26"></a>
  <button type="button" class="backbtn" disabled={!nav.canBack} onclick={back} title="Zurück zur vorigen Seite (Alt + ←)" aria-label="Zurück"><span aria-hidden="true">←</span><span class="backtext">Zurück</span></button>
  {#if demo}<span class="demo" title="Läuft im Browser mit dem Mock-Kern: Nichts wird gespeichert.">Demo</span>{/if}
  <button type="button" class="navbtn" aria-expanded={open} aria-controls="navpanel" onclick={() => (open = !open)}><span aria-hidden="true">☰</span> Menü</button>
  <div class="navpanel" class:open id="navpanel">
    <div class="maintabs">
      {#each tabs as [key, label, icon], n (key)}
        {@const [pre, hk, post] = splitLabel(label, letters[n])}
        {@const alt = hk ? hint(hk) : ""}
        <a href={href(`/${key}`)} class:active={activeSection === key} aria-current={activeSection === key ? "page" : undefined} data-label={label} data-route={key}
          title={key === "hilfe" ? (alt ? `${alt} oder F1` : "F1") : alt || undefined}
          aria-keyshortcuts={key === "hilfe" ? (hk ? `Alt+${hk.toUpperCase()} F1` : "F1") : hk ? `Alt+${hk.toUpperCase()}` : undefined}><span class="tablabel"><Icon name={icon} /><span>{pre}{#if hk}<u class="hk">{hk}</u>{/if}{post}</span></span></a>
      {/each}
    </div>
    <span class="spacer"></span>
    {#if app.sync}
      <a class="navitem syncdot" href={href("/einstellungen/geraete")} data-state={app.sync.state} title={app.sync.error || SYNC[app.sync.state]}>
        <i aria-hidden="true"></i><span class="synctext">{SYNC[app.sync.state]}{app.sync.pending && app.sync.state !== "off" ? ` (${app.sync.pending} offen)` : ""}</span></a>
    {/if}
    <button type="button" class="link navitem" onclick={lock} title="easyPrax sperren" aria-label="Sperren"><Icon name="lock" /><span class="locktext">Sperren</span></button>
  </div>
</nav>
