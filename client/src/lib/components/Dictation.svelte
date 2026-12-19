<script lang="ts">
  // Microphone button for one textarea (session notes). Click: record; click again or Esc: stop, transcribe on
  // the device, insert the text at the cursor. Never saves on its own. Renders nothing while no model is
  // installed (Einstellungen → Sitzungen → Diktat). Audio stays in the Rust shell; this component only sees the text.
  import { onDestroy } from "svelte";
  import { call } from "../api";
  import { formatDuration, insertText, type DictationState } from "../dictation";
  import { dictation, refreshDictation } from "../dictation.svelte";
  import { errorCode, errorText } from "../state.svelte";

  let { target, value = $bindable("") }: { target: string; value?: string } = $props();

  let phase = $state<"idle" | "starting" | "recording" | "stopping" | "transcribing">("idle");
  let elapsed = $state(0);
  let level = $state(0);
  let progress = $state(0);
  let audioSeconds = $state(0);
  let error = $state("");
  let timer: ReturnType<typeof setTimeout> | null = null;
  let lastTouch = 0;

  void refreshDictation();

  const mine = $derived(dictation.field === target);
  const elsewhere = $derived(dictation.field !== null && !mine);

  function clearTimer(): void {
    if (timer) clearTimeout(timer);
    timer = null;
  }

  function finish(): void {
    clearTimer();
    phase = "idle";
    if (dictation.field === target) dictation.field = null;
    window.removeEventListener("keydown", onKey, true);
  }

  /** Speaking is activity: keep the auto-lock away while a dictation runs. */
  function keepAwake(): void {
    if (Date.now() - lastTouch < 60000) return;
    lastTouch = Date.now();
    call("touch", {}).catch(() => {});
  }

  function apply(s: DictationState): void {
    if (s.phase === "recording") {
      phase = "recording"; elapsed = s.elapsed_ms; level = s.level;
      if (s.full) void stop();
    } else if (s.phase === "transcribing") {
      phase = "transcribing"; progress = s.progress; audioSeconds = s.audio_seconds; elapsed = s.elapsed_ms;
    } else if (s.phase === "done") {
      insert(s.text);
      finish();
    } else if (s.phase === "error") {
      error = s.error;
      finish();
    } else {
      finish();
    }
  }

  function insert(text: string): void {
    const el = document.getElementById(target) as HTMLTextAreaElement | null;
    // The formatted note editor is no textarea: the text goes to the end there.
    const r = insertText(value ?? "", text, el?.selectionStart ?? null, el?.selectionEnd ?? null);
    value = r.value;
    if (el) {
      // after Svelte has written the new value into the textarea
      queueMicrotask(() => { el.focus(); if (el.setSelectionRange) el.setSelectionRange(r.caret, r.caret); });
    }
  }

  async function poll(): Promise<void> {
    timer = null;
    try {
      keepAwake();
      apply(await call("dictation_state", {}));
    } catch (e) {
      error = errorText(e);
      finish();
      return;
    }
    if (phase === "recording" || phase === "transcribing") timer = setTimeout(poll, phase === "recording" ? 250 : 500);
  }

  async function start(): Promise<void> {
    error = "";
    phase = "starting";
    dictation.field = target;
    try {
      apply(await call("dictation_start", {}));
      window.addEventListener("keydown", onKey, true);
      timer = setTimeout(poll, 250);
    } catch (e) {
      error = errorText(e);
      if (errorCode(e) === "no_model") void refreshDictation(true);
      finish();
    }
  }

  async function stop(): Promise<void> {
    if (phase !== "recording") return;
    clearTimer();
    phase = "stopping";
    window.removeEventListener("keydown", onKey, true);
    try {
      apply(await call("dictation_stop", {}));
      // apply() moved the phase on: "transcribing" polls, "idle" (text inserted or error shown) is done
      if ((phase as string) !== "idle") timer = setTimeout(poll, 500);
    } catch (e) {
      error = errorText(e);
      finish();
    }
  }

  async function cancel(): Promise<void> {
    finish();
    try { await call("dictation_cancel", {}); } catch { /* nothing left to wipe */ }
  }

  function onKey(e: KeyboardEvent): void {
    if (e.key === "Escape" && phase === "recording") {
      e.preventDefault();
      e.stopPropagation();
      void stop();
    }
  }

  function toggle(): void {
    if (phase === "recording") void stop();
    else if (phase === "idle") void start();
  }

  onDestroy(() => {
    // leaving the form (or the app locking) must not leave the microphone open or a text behind
    if (phase !== "idle") void cancel();
    clearTimer();
    window.removeEventListener("keydown", onKey, true);
  });
</script>

{#if dictation.ready}
  <div class="dictation" class:active={phase !== "idle"}>
    <button type="button" class="mic" class:recording={phase === "recording"} onclick={toggle}
      disabled={elsewhere || phase === "starting" || phase === "stopping" || phase === "transcribing"}
      aria-pressed={phase === "recording"} aria-controls={target}
      title={phase === "recording" ? "Aufnahme beenden (Esc)" : "Diktieren: Text sprechen statt tippen"}>
      <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
        {#if phase === "recording"}<rect x="7" y="7" width="10" height="10" rx="1.5" fill="currentColor" stroke="none"/>
        {:else}<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>{/if}
      </svg>
      <span class="sr">{phase === "recording" ? "Aufnahme beenden" : "Diktieren"}</span>
    </button>
    {#if phase === "starting"}<span class="muted busy">Mikrofon wird geöffnet</span>
    {:else if phase === "recording"}
      <span class="rec" role="status"><span class="dot" aria-hidden="true"></span>Aufnahme {formatDuration(elapsed)}</span>
      <span class="level" aria-hidden="true"><span style:width="{Math.min(100, Math.round(level * 250))}%"></span></span>
      <small class="muted">Klick auf ■ oder Esc beendet</small>
    {:else if phase === "stopping" || phase === "transcribing"}
      <span class="muted busy" role="status">Wird transkribiert{progress ? ` (${progress} %)` : ""}</span>
      {#if phase === "transcribing" && elapsed > Math.max(20000, audioSeconds * 2000)}
        <small class="muted">Das dauert auf diesem Gerät länger; bitte warten.</small>
      {/if}
      <button type="button" class="link quiet" onclick={cancel}>Abbrechen</button>
    {/if}
    {#if error}<span class="msg error inline" role="alert">{error}</span>{/if}
  </div>
{/if}

<style>
  .dictation { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; margin-top: 4px; min-height: 30px; }
  .mic { display: inline-flex; align-items: center; justify-content: center; width: 30px; height: 30px; border-radius: 50%;
    border: 2px solid var(--accent); background: var(--card); color: var(--accent); cursor: pointer; padding: 0; }
  .mic:not(.recording):hover:not(:disabled) { background: var(--soft); }
  .mic:disabled { opacity: .35; cursor: default; }
  .mic.recording { background: var(--err); border-color: var(--err); color: #fff; }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
  .rec { display: inline-flex; align-items: center; gap: 6px; font-weight: 600; color: var(--err); font-variant-numeric: tabular-nums; }
  .dot { width: 10px; height: 10px; border-radius: 50%; background: var(--err); animation: blink 1s steps(2, start) infinite; }
  .level { display: inline-block; width: 60px; height: 6px; border-radius: 3px; background: var(--line); overflow: hidden; }
  .level span { display: block; height: 100%; background: var(--ok); transition: width .2s; }
  .msg.inline { margin: 0; padding: 2px 8px; }
  @keyframes blink { to { visibility: hidden; } }
  @media (prefers-reduced-motion: reduce) { .dot { animation: none; } }
</style>
