<script lang="ts">
  import { onMount } from "svelte";
  import { call } from "./lib/api";
  import { app, refreshState } from "./lib/state.svelte";
  import ConfirmHost from "./lib/components/ConfirmHost.svelte";
  import Toasts from "./lib/components/Toasts.svelte";
  import Tooltip from "./lib/components/Tooltip.svelte";
  import BackToTop from "./lib/components/BackToTop.svelte";
  import UpdateBanner from "./lib/components/UpdateBanner.svelte";
  import { checkOnStart, checkOnUnlock } from "./lib/update.svelte";
  import Start from "./routes/Start.svelte";
  import Unlock from "./routes/Unlock.svelte";
  import Main from "./routes/Main.svelte";
  import Terms from "./routes/Terms.svelte";
  import { acceptedAt } from "./lib/terms";
  import { installTextareaAutocorrect } from "./lib/autocorrect";

  const stage = $derived(app.state?.stage);
  // Nutzungsbedingungen first, on every device, before setup, unlock or anything else (lib/terms.ts).
  let termsOk = $state(acceptedAt() !== "");

  // Always check for updates when the vault is unlocked and show the alert banner if a new version exists.
  let wasUnlocked = false;
  $effect(() => {
    const nowUnlocked = stage === "unlocked";
    if (nowUnlocked && !wasUnlocked) void checkOnUnlock();
    wasUnlocked = nowUnlocked;
  });

  onMount(() => {
    void refreshState();
    // Self-update: ask the releases server at start and once a day, in the background; no answer = no banner.
    void checkOnStart();
    const daily = setInterval(checkOnStart, 24 * 3600 * 1000);
    // Auto-lock: the core locks after idle time. The UI reports activity at most once a minute and asks for the
    // stage every 30 s and when the window gets the focus; a locked core brings up the unlock screen.
    let lastTouch = 0;
    const activity = () => {
      if (app.state?.stage !== "unlocked" || Date.now() - lastTouch < 60000) return;
      lastTouch = Date.now();
      call("touch", {}).catch(() => {});
    };
    const poll = () => { if (app.state && app.state.stage !== "new" && app.state.stage !== "setup_pending") void refreshState(); };
    const timer = setInterval(poll, 30000);
    const events = ["pointerdown", "keydown", "wheel", "touchstart"] as const;
    events.forEach((e) => window.addEventListener(e, activity, { passive: true }));
    window.addEventListener("focus", poll);
    const stopAutocorrect = installTextareaAutocorrect();
    return () => {
      stopAutocorrect();
      clearInterval(timer);
      clearInterval(daily);
      events.forEach((e) => window.removeEventListener(e, activity));
      window.removeEventListener("focus", poll);
    };
  });
</script>

<UpdateBanner />
<Toasts />
{#if !app.ready}
  <main><p class="muted busy">easyPrax wird geladen</p></main>
{:else if !app.state}
  <main><div class="card login"><p class="msg error" role="alert">Der Kern der Anwendung antwortet nicht.</p>
    <button type="button" class="btn block" onclick={() => refreshState()}>Noch einmal versuchen</button></div></main>
{:else if !termsOk}
  <Terms onaccept={() => (termsOk = true)} />
{:else if stage === "new" || stage === "setup_pending"}
  <Start />
{:else if stage === "locked"}
  <Unlock />
{:else}
  <Main />
{/if}
<ConfirmHost />
<Tooltip />
<BackToTop />
