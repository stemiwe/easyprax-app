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
  import { autocorrectWord, extractWordBefore, isTriggerChar } from "../autocorrect";
  import { fromNode, toHtml } from "../richtext";
  import { core } from "../state.svelte";
  import { loadLook, type Look } from "../theme";

  type SpellErr = { word: string; start: number; end: number; suggestions: string[] };
  type RtUndo = { node: Text; start: number; original: string; replacement: string; trigger: string };

  // `full`: a button makes the field fill the window (Esc or the button closes it); `toolbar`: extra controls in the bar
  // (the dictation button), which stay reachable in full screen.
  let { value = $bindable(""), id, rows = 4, label, full = false, lists = false, toolbar }: { value?: string; id: string; rows?: number; label: string; full?: boolean; lists?: boolean; toolbar?: Snippet } = $props();
  let big = $state(false);
  let el: HTMLDivElement | undefined = $state();
  let active = $state({ b: false, i: false, u: false, ul: false, ol: false });
  let spellEnabled = $state(loadLook().spellcheck);
  let autocorrectEnabled = $state(loadLook().autocorrect);
  let spellErrors = $state<SpellErr[]>([]);
  let activeErr = $state<SpellErr | null>(null);
  let spellTimer: ReturnType<typeof setTimeout> | null = null;
  let spellSeq = 0;
  let lastAutoUndo: RtUndo | null = null;
  let autoApplying = false;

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
      autocorrectEnabled = detail.autocorrect;
      scheduleSpellcheck();
    }
  }

  function tryRichTextAutocorrect(ev: Event): void {
    if (autoApplying || !autocorrectEnabled || !el) return;
    const ie = ev as InputEvent;
    if (ie.isComposing) return;
    if (ie.inputType && ie.inputType !== "insertText") return;
    const sel = getSelection();
    if (!sel || !sel.isCollapsed || !sel.anchorNode || sel.anchorNode.nodeType !== Node.TEXT_NODE) return;
    const node = sel.anchorNode as Text;
    if (!el.contains(node)) return;
    const pos = sel.anchorOffset;
    if (pos < 3) return;
    const data = node.data;
    const trigger = data[pos - 1];
    if (!isTriggerChar(trigger)) return;
    const hit = extractWordBefore(data, pos - 1);
    if (!hit) return;

    void autocorrectWord(hit.word).then((replacement) => {
      if (!replacement || replacement === hit.word || !el || !el.contains(node)) return;
      const curSel = getSelection();
      if (!curSel || !curSel.isCollapsed || curSel.anchorNode !== node || curSel.anchorOffset !== pos) return;
      if (node.data.slice(hit.start, hit.end + 1) !== hit.word + trigger) return;
      autoApplying = true;
      try {
        const r = document.createRange();
        r.setStart(node, hit.start);
        r.setEnd(node, hit.end);
        curSel.removeAllRanges();
        curSel.addRange(r);
        document.execCommand("insertText", false, replacement);
        // Place caret back right after the trigger character.
        const caretPos = hit.start + replacement.length + trigger.length;
        const targetNode = curSel.anchorNode?.nodeType === Node.TEXT_NODE ? (curSel.anchorNode as Text) : node;
        if (el.contains(targetNode) && caretPos <= targetNode.data.length) {
          const after = document.createRange();
          after.setStart(targetNode, caretPos);
          after.collapse(true);
          curSel.removeAllRanges();
          curSel.addRange(after);
          lastAutoUndo = { node: targetNode, start: hit.start, original: hit.word, replacement, trigger };
        }
        value = fromNode(el);
        refresh();
        scheduleSpellcheck();
      } finally {
        autoApplying = false;
      }
    });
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

  function onEditorInput(ev: Event): void {
    if (!autoApplying) lastAutoUndo = null;
    sync();
    tryRichTextAutocorrect(ev);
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
    if (e.key === "Backspace" && !e.ctrlKey && !e.metaKey && !e.altKey && lastAutoUndo && el) {
      const u = lastAutoUndo;
      const sel = getSelection();
      const expectedEnd = u.start + u.replacement.length + u.trigger.length;
      if (sel && sel.isCollapsed && sel.anchorNode === u.node && sel.anchorOffset === expectedEnd
          && u.node.data.slice(u.start, expectedEnd) === u.replacement + u.trigger) {
        e.preventDefault();
        lastAutoUndo = null;
        autoApplying = true;
        try {
          const r = document.createRange();
          r.setStart(u.node, u.start);
          r.setEnd(u.node, expectedEnd);
          sel.removeAllRanges();
          sel.addRange(r);
          document.execCommand("insertText", false, u.original + u.trigger);
          sync();
        } finally {
          autoApplying = false;
        }
        return;
      }
      lastAutoUndo = null;
    } else if (e.key !== "Shift") {
      lastAutoUndo = null;
    }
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
    style:min-height="{rows * 1.6 + 1}em" oninput={onEditorInput} onkeydown={keydown} onpaste={paste} onkeyup={refresh} onmouseup={refresh} onfocus={refresh}></div>
</div>
