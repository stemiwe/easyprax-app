// Pure helpers for the self-update UI (state and calls in update.svelte.ts, tested in update.test.ts).

import type { UpdateCheck, UpdateStatus } from "./api";

/** "1,2 MB" style, German decimal comma. */
export function megabytes(bytes: number): string {
  return (bytes / 1_000_000).toLocaleString("de-AT", { minimumFractionDigits: 1, maximumFractionDigits: 1 }) + " MB";
}

/** 0–100 while downloading with a known size, else null (indeterminate). */
export function percent(s: UpdateStatus): number | null {
  if (s.phase === "installing") return 100;
  if (s.phase !== "downloading" || !s.total) return null;
  return Math.min(100, Math.round((s.downloaded / s.total) * 100));
}

export function progressText(s: UpdateStatus): string {
  switch (s.phase) {
    case "downloading":
      return s.total ? `Wird geladen: ${megabytes(s.downloaded)} von ${megabytes(s.total)}` : `Wird geladen: ${megabytes(s.downloaded)}`;
    case "installing": return "Wird installiert; easyPrax startet gleich neu.";
    case "error": return s.error || "Das Update hat nicht geklappt.";
    default: return "";
  }
}

/** Result line of "Nach Updates suchen". */
export function checkText(c: UpdateCheck): string {
  if (!c.available) return `easyPrax ist aktuell (Version ${c.current}).`;
  const kind = c.available.prerelease ? "Testversion" : "Version";
  return `Neue ${kind} ${c.available.version} verfügbar (installiert: ${c.current}).`;
}

/** Semver order (prerelease < its final, numeric identifiers as numbers, build metadata ignored): <0, 0, >0.
 *  Same rules as the Rust updater; used by the mock and tests. */
export function compareVersions(a: string, b: string): number {
  const split = (v: string) => {
    const [core, pre = ""] = v.split("+")[0].split(/-(.*)/s);
    return { nums: core.split(".").map(Number), pre: pre ? pre.split(".") : [] };
  };
  const x = split(a), y = split(b);
  for (let i = 0; i < 3; i++) if ((x.nums[i] ?? 0) !== (y.nums[i] ?? 0)) return (x.nums[i] ?? 0) - (y.nums[i] ?? 0);
  if (!x.pre.length || !y.pre.length) return y.pre.length - x.pre.length; // no prerelease = higher
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i], q = y.pre[i];
    if (p === undefined) return -1;
    if (q === undefined) return 1;
    if (p === q) continue;
    const pn = /^\d+$/.test(p), qn = /^\d+$/.test(q);
    if (pn && qn) return Number(p) - Number(q);
    if (pn !== qn) return pn ? -1 : 1;           // numeric < alphanumeric
    return p < q ? -1 : 1;
  }
  return 0;
}

/** Hidden rc switch: true on the `n`th tap with at most `gapMs` between taps (then starts over). */
export function tapCounter(n = 5, gapMs = 1500): (now?: number) => boolean {
  let count = 0, last = -Infinity;
  return (now = Date.now()) => {
    count = now - last <= gapMs ? count + 1 : 1;
    last = now;
    if (count < n) return false;
    count = 0;
    return true;
  };
}

/** Release notes as section headings, paragraphs, and bullet lists.
 *  Headings: Markdown `## Heading` / `### Heading` or structured section titles (`Neue Features`, `Verbesserungen`, `Bugfixes`). */
export type NoteBlock = { kind: "h"; text: string } | { kind: "p"; text: string } | { kind: "ul"; items: string[] };
const SECTION_RE = /^(?:Neue Features|Verbesserungen|Bugfixes):?$/i;

export function noteBlocks(notes: string): NoteBlock[] {
  const out: NoteBlock[] = [];
  for (const raw of notes.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;
    const heading = /^#{1,4}\s+(.*)$/.exec(line);
    if (heading) {
      out.push({ kind: "h", text: heading[1].trim() });
      continue;
    }
    if (SECTION_RE.test(line)) {
      out.push({ kind: "h", text: line.replace(/:$/, "") });
      continue;
    }
    const item = /^[-*]\s+(.*)$/.exec(line);
    const last = out[out.length - 1];
    if (item) {
      if (last?.kind === "ul") last.items.push(item[1]);
      else out.push({ kind: "ul", items: [item[1]] });
    } else if (last?.kind === "p") last.text += " " + line;
    else out.push({ kind: "p", text: line });
  }
  return out;
}
