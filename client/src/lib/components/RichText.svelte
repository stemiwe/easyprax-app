<script module lang="ts">
  const highlightBuckets = new Map<string, Range[]>();
  function syncGlobalHighlight(): void {
    const g = globalThis as unknown as { CSS?: { highlights?: Map<string, unknown> }; Highlight?: new (...r: Range[]) => unknown };
    if (!g.CSS?.highlights || !g.Highlight) return;
    const all: Range[] = [];
    for (const list of highlightBuckets.values()) all.push(...list);
    if (all.length) g.CSS.highlights.set("ep-spell", new g.Highlight(...all));
    else g.CSS.highlights.delete("ep-spell");
  }
</script>

<script lang="ts">
  // Editor with basic formatting (fett, kursiv, unterstrichen; `lists`: also bullet and numbered lists) for letterhead, registration note and session notes. Stores the small
  // markup of `richtext.ts`; Enter makes a new line, pasted text comes in without formatting.
  import { onDestroy, onMount, type Snippet } from "svelte";
  import { fromNode, toHtml } from "../richtext";
  import { core } from "../state.svelte";
  import { loadLook, type Look } from "../theme";

  type SpellErr = { word: string; start: number; end: number; suggestions: string[] };

  // `full`: a button makes the field fill the window (Esc or the button closes it); `toolbar`: extra controls in the bar
  // (the dictation button), which stay reachable in full screen.
  let { value = $bindable(""), id, rows = 4, label, full = false, lists = false, toolbar }: { value?: string; id: string; rows?: number; label: string; full?: boolean; lists?: boolean; toolbar?: Snippet } = $props();
  let big = $state(false);
  let el: HTMLDivElement | undefined = $state();
  let active = $state({ b: false, i: false, u: false, ul: false, ol: false });
  let spellEnabled = $state(loadLook().spellcheck);
  let spellErrors = $state<SpellErr[]>([]);
  let activeErr = $state<SpellErr | null>(null);
  let spellTimer: ReturnType<typeof setTimeout> | null = null;
  let spellSeq = 0;

  function collectTextNodes(root: Node): { node: Text; start: number; end: number }[] {
    const out: { node: Text; start: number; end: number }[] = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    let offset = 0;
    let cur: Node | null;
    while ((cur = walker.nextNode())) {
      const t = cur as Text;
      const len = t.data.length;
      if (len > 0) {
        out.push({ node: t, start: offset, end: offset + len });
        offset += len;
      }
    }
    return out;
  }

  function clearHighlight(): void {
    highlightBuckets.delete(id);
    syncGlobalHighlight();
  }

  function applyHighlights(errs: SpellErr[]): void {
    if (!el || !spellEnabled || !errs.length) {
      clearHighlight();
      return;
    }
    const nodes = collectTextNodes(el);
    const ranges: Range[] = [];
    for (const err of errs) {
      const startEntry = nodes.find((n) => err.start >= n.start && err.start < n.end);
      const endEntry = nodes.find((n) => err.end > n.start && err.end <= n.end);
      if (startEntry && endEntry) {
        try {
          const r = document.createRange();
          r.setStart(startEntry.node, err.start - startEntry.start);
          r.setEnd(endEntry.node, err.end - endEntry.start);
          ranges.push(r);
        } catch { /* ignore stale offset */ }
      }
    }
    if (ranges.length) highlightBuckets.set(id, ranges);
    else highlightBuckets.delete(id);
    syncGlobalHighlight();
  }

  function scheduleSpellcheck(): void {
    if (spellTimer) clearTimeout(spellTimer);
    if (!spellEnabled || !el) {
      spellErrors = [];
      activeErr = null;
      clearHighlight();
      return;
    }
    const nodes = collectTextNodes(el);
    const flat = nodes.map((n) => n.node.data).join("");
    if (!flat.trim()) {
      spellErrors = [];
      activeErr = null;
      clearHighlight();
      return;
    }
    const seq = ++spellSeq;
    spellTimer = setTimeout(async () => {
      try {
        const res = await core("spellcheck_check", { text: flat });
        if (seq !== spellSeq || !spellEnabled) return;
        spellErrors = res.errors ?? [];
        applyHighlights(spellErrors);
        updateActiveErr();
      } catch { /* ignore if locked/unavailable */ }
    }, 500);
  }

  function updateActiveErr(): void {
    if (!el || !spellEnabled || !spellErrors.length) { activeErr = null; return; }
    const sel = getSelection();
    if (!sel || !sel.anchorNode || !el.contains(sel.anchorNode)) { activeErr = null; return; }
    const nodes = collectTextNodes(el);
    const entry = nodes.find((n) => n.node === sel.anchorNode);
    if (!entry) { activeErr = null; return; }
    const pos = entry.start + sel.anchorOffset;
    activeErr = spellErrors.find((e) => pos >= e.start && pos <= e.end) ?? null;
  }

  function applySuggestion(err: SpellErr, replacement: string): void {
    if (!el) return;
    const nodes = collectTextNodes(el);
    const startEntry = nodes.find((n) => err.start >= n.start && err.start < n.end);
    const endEntry = nodes.find((n) => err.end > n.start && err.end <= n.end);
    if (!startEntry || !endEntry) return;
    const r = document.createRange();
    r.setStart(startEntry.node, err.start - startEntry.start);
    r.setEnd(endEntry.node, err.end - endEntry.start);
    const sel = getSelection();
    if (!sel) return;
    el.focus();
    sel.removeAllRanges();
    sel.addRange(r);
    document.execCommand("insertText", false, replacement);
    activeErr = null;
    sync();
  }

  function onLookChange(ev: Event): void {
    const detail = (ev as CustomEvent<Look>).detail;
    if (detail) {
      spellEnabled = detail.spellcheck;
      scheduleSpellcheck();
    }
  }

  onMount(() => {
    if (el) el.innerHTML = toHtml(value);
    window.addEventListener("easyprax-look", onLookChange);
    scheduleSpellcheck();
  });
  onDestroy(() => {
    window.removeEventListener("easyprax-look", onLookChange);
    if (spellTimer) clearTimeout(spellTimer);
    clearHighlight();
  });

  // A change from outside (dictation, reload) shows in the editor; the editor's own changes already match.
  $effect(() => {
    const v = value;
    if (el && v !== fromNode(el)) {
      el.innerHTML = toHtml(v);
      scheduleSpellcheck();
    }
  });

  function toggleFull(): void {
    big = !big;
    if (big) queueMicrotask(() => el?.focus());
  }
  function winkey(e: KeyboardEvent): void {
    if (big && e.key === "Escape") { e.preventDefault(); big = false; }
  }

  function sync(): void {
    if (el) value = fromNode(el);
    refresh();
    scheduleSpellcheck();
  }
  function refresh(): void {
    try {
      active = { b: document.queryCommandState("bold"), i: document.queryCommandState("italic"), u: document.queryCommandState("underline"), ul: lists && document.queryCommandState("insertUnorderedList"), ol: lists && document.queryCommandState("insertOrderedList") };
    } catch { /* not supported: buttons just don't light up */ }
    updateActiveErr();
  }
  function format(cmd: "bold" | "italic" | "underline"): void {
    el?.focus();
    document.execCommand("styleWithCSS", false, "false");
    document.execCommand(cmd);
    sync();
  }
  function list(cmd: "insertUnorderedList" | "insertOrderedList"): void {
    el?.focus();
    document.execCommand(cmd);
    sync();
  }
  // Inside a list Enter makes the next item (browser default; an empty item ends the list).
  function inList(): boolean {
    const n = getSelection()?.anchorNode;
    const e = n && (n.nodeType === 1 ? (n as Element) : n.parentElement);
    return !!e?.closest("li") && !!el?.contains(e);
  }
  function keydown(e: KeyboardEvent): void {
    if (e.key === "Enter" && lists && inList()) return;
    if (e.key === "Enter") { e.preventDefault(); document.execCommand("insertLineBreak"); sync(); }
  }
  function paste(e: ClipboardEvent): void {
    e.preventDefault();
    document.execCommand("insertText", false, e.clipboardData?.getData("text/plain") ?? "");
    sync();
  }
</script>

<svelte:window onkeydown={winkey} />
<div class="richtext" class:big>
  <div class="rt-bar" role="toolbar" aria-label="{label}: Formatierung">
    <button type="button" class:on={active.b} aria-pressed={active.b} title="Fett (Strg+B)" onmousedown={(e) => e.preventDefault()} onclick={() => format("bold")}><b>F</b></button>
    <button type="button" class:on={active.i} aria-pressed={active.i} title="Kursiv (Strg+I)" onmousedown={(e) => e.preventDefault()} onclick={() => format("italic")}><i>K</i></button>
    <button type="button" class:on={active.u} aria-pressed={active.u} title="Unterstrichen (Strg+U)" onmousedown={(e) => e.preventDefault()} onclick={() => format("underline")}><u>U</u></button>
    {#if lists}
      <button type="button" class:on={active.ul} aria-pressed={active.ul} title="Aufzählung (Liste mit Punkten)" aria-label="Aufzählung" onmousedown={(e) => e.preventDefault()} onclick={() => list("insertUnorderedList")}>•&nbsp;≡</button>
      <button type="button" class:on={active.ol} aria-pressed={active.ol} title="Nummerierte Liste" aria-label="Nummerierte Liste" onmousedown={(e) => e.preventDefault()} onclick={() => list("insertOrderedList")}>1.&nbsp;≡</button>
    {/if}
    {#if toolbar}<span class="rt-extra">{@render toolbar()}</span>{/if}
    {#if full}<button type="button" class="rt-full" aria-pressed={big} title={big ? "Vollbild beenden (Esc)" : "Vollbild"} aria-label={big ? "Vollbild beenden" : "Vollbild"} onclick={toggleFull}>{big ? "✕" : "⛶"}</button>{/if}
  </div>
  {#if spellEnabled && activeErr}
    <div class="rt-spell" role="region" aria-label="Rechtschreibvorschläge">
      <span class="muted">„{activeErr.word}“:</span>
      {#if activeErr.suggestions.length}
        {#each activeErr.suggestions as sug (sug)}
          <button type="button" class="btn small secondary" onmousedown={(e) => e.preventDefault()} onclick={() => applySuggestion(activeErr!, sug)}>{sug}</button>
        {/each}
      {:else}
        <span class="muted">kein Vorschlag</span>
      {/if}
    </div>
  {/if}
  <div bind:this={el} {id} class="rt-area" contenteditable="true" spellcheck={spellEnabled} lang="de-AT" role="textbox" aria-multiline="true" aria-label={label} tabindex="0"
    style:min-height="{rows * 1.6 + 1}em" oninput={sync} onkeydown={keydown} onpaste={paste} onkeyup={refresh} onmouseup={refresh} onfocus={refresh}></div>
</div>
