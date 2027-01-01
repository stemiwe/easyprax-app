// Offline German (de_AT) autocorrect helper for <textarea> and RichText editors.
// Only runs when Einstellungen -> Oberfläche -> Automatische Korrektur is on, skips elements with
// spellcheck="false" (codes, passwords, IBAN, CSV/bank imports), and lets Backspace undo the last fix.

import { core } from "./state.svelte";
import { loadLook } from "./theme";

const CACHE_MAX = 500;
const cache = new Map<string, string | null>();
const TRIGGER = /^[\s.,;:!?)]$/;
const WORD_TAIL = /(?:^|[\s([{"„‚'»«])([A-Za-zÄÖÜäöüß]{2,40})$/;

export function isTriggerChar(ch: string): boolean {
  return ch.length === 1 && TRIGGER.test(ch);
}

/** Extracts the trailing pure-alphabetic word immediately before `triggerPos` if it starts at a clean word boundary. */
export function extractWordBefore(text: string, triggerPos: number): { word: string; start: number; end: number } | null {
  if (triggerPos < 2) return null;
  const before = text.slice(0, triggerPos);
  const m = WORD_TAIL.exec(before);
  if (!m) return null;
  const word = m[1];
  const end = triggerPos;
  const start = end - word.length;
  // Never autocorrect inside `${variable}` placeholders.
  if (start >= 2 && before.slice(start - 2, start) === "${") return null;
  return { word, start, end };
}

export async function autocorrectWord(word: string): Promise<string | null> {
  if (cache.has(word)) return cache.get(word) ?? null;
  try {
    const res = await core("spellcheck_autocorrect", { word });
    const rep = res?.replacement ?? null;
    if (cache.size >= CACHE_MAX) cache.clear();
    cache.set(word, rep);
    return rep;
  } catch {
    return null;
  }
}

export function clearAutocorrectCache(): void {
  cache.clear();
}

interface TextareaUndo {
  el: HTMLTextAreaElement;
  start: number;
  original: string;
  replacement: string;
  trigger: string;
}

/** Installs a delegated autocorrect + Backspace-undo listener for all prose <textarea> elements. */
export function installTextareaAutocorrect(): () => void {
  let lastUndo: TextareaUndo | null = null;
  let internal = false;

  const onInput = (ev: Event) => {
    if (internal) return;
    const target = ev.target;
    if (!(target instanceof HTMLTextAreaElement)) return;
    lastUndo = null;
    if (target.readOnly || target.disabled) return;
    if (target.getAttribute("spellcheck") === "false") return;
    if (!loadLook().autocorrect) return;
    const ie = ev as InputEvent;
    if (ie.isComposing) return;
    if (ie.inputType && ie.inputType !== "insertText" && ie.inputType !== "insertLineBreak") return;
    const pos = target.selectionStart;
    if (pos === null || pos !== target.selectionEnd || pos < 3) return;
    const val = target.value;
    const trigger = val[pos - 1];
    if (!isTriggerChar(trigger)) return;
    const hit = extractWordBefore(val, pos - 1);
    if (!hit) return;

    void autocorrectWord(hit.word).then((replacement) => {
      if (!replacement || replacement === hit.word) return;
      if (document.activeElement !== target) return;
      if (target.selectionStart !== pos || target.selectionEnd !== pos) return;
      if (target.value.slice(hit.start, hit.end + 1) !== hit.word + trigger) return;
      internal = true;
      try {
        target.setRangeText(replacement, hit.start, hit.end, "preserve");
        const nextPos = hit.start + replacement.length + trigger.length;
        target.setSelectionRange(nextPos, nextPos);
        target.dispatchEvent(new Event("input", { bubbles: true }));
        lastUndo = { el: target, start: hit.start, original: hit.word, replacement, trigger };
      } finally {
        internal = false;
      }
    });
  };

  const onKeyDown = (ev: KeyboardEvent) => {
    if (!lastUndo) return;
    const target = ev.target;
    if (ev.key !== "Backspace" || ev.ctrlKey || ev.metaKey || ev.altKey || target !== lastUndo.el) {
      if (ev.key !== "Shift") lastUndo = null;
      return;
    }
    const u = lastUndo;
    const expectedEnd = u.start + u.replacement.length + u.trigger.length;
    if (u.el.selectionStart !== expectedEnd || u.el.selectionEnd !== expectedEnd) {
      lastUndo = null;
      return;
    }
    if (u.el.value.slice(u.start, expectedEnd) !== u.replacement + u.trigger) {
      lastUndo = null;
      return;
    }
    ev.preventDefault();
    lastUndo = null;
    internal = true;
    try {
      u.el.setRangeText(u.original + u.trigger, u.start, expectedEnd, "end");
      u.el.dispatchEvent(new Event("input", { bubbles: true }));
    } finally {
      internal = false;
    }
  };

  const clearUndo = () => { lastUndo = null; };

  document.addEventListener("input", onInput, true);
  document.addEventListener("keydown", onKeyDown, true);
  document.addEventListener("pointerdown", clearUndo, true);
  return () => {
    document.removeEventListener("input", onInput, true);
    document.removeEventListener("keydown", onKeyDown, true);
    document.removeEventListener("pointerdown", clearUndo, true);
  };
}
