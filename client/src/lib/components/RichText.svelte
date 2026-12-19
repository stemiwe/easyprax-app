<script lang="ts">
  // Editor with basic formatting (fett, kursiv, unterstrichen; `lists`: also bullet and numbered lists) for letterhead, registration note and session notes. Stores the small
  // markup of `richtext.ts`; Enter makes a new line, pasted text comes in without formatting.
  import { onMount, type Snippet } from "svelte";
  import { fromNode, toHtml } from "../richtext";

  // `full`: a button makes the field fill the window (Esc or the button closes it); `toolbar`: extra controls in the bar
  // (the dictation button), which stay reachable in full screen.
  let { value = $bindable(""), id, rows = 4, label, full = false, lists = false, toolbar }: { value?: string; id: string; rows?: number; label: string; full?: boolean; lists?: boolean; toolbar?: Snippet } = $props();
  let big = $state(false);
  let el: HTMLDivElement | undefined = $state();
  let active = $state({ b: false, i: false, u: false, ul: false, ol: false });

  onMount(() => { if (el) el.innerHTML = toHtml(value); });

  // A change from outside (dictation, reload) shows in the editor; the editor's own changes already match.
  $effect(() => {
    const v = value;
    if (el && v !== fromNode(el)) el.innerHTML = toHtml(v);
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
  }
  function refresh(): void {
    try {
      active = { b: document.queryCommandState("bold"), i: document.queryCommandState("italic"), u: document.queryCommandState("underline"), ul: lists && document.queryCommandState("insertUnorderedList"), ol: lists && document.queryCommandState("insertOrderedList") };
    } catch { /* not supported: buttons just don't light up */ }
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
  <div bind:this={el} {id} class="rt-area" contenteditable="true" role="textbox" aria-multiline="true" aria-label={label} tabindex="0"
    style:min-height="{rows * 1.6 + 1}em" oninput={sync} onkeydown={keydown} onpaste={paste} onkeyup={refresh} onmouseup={refresh} onfocus={refresh}></div>
</div>
