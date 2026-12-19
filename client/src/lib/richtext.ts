// The small markup of practice texts (letterhead, registration note): literal text, line breaks, and only
// <b>, <i>, <u> (the core's `rich.rs` prints exactly these). Session notes also take lists: a whole line
// `<ul><li>a</li><li>b</li></ul>` (or `<ol>`), items with the same three tags, no nesting. Converts to and from the editor's HTML.

const esc = (t: string) => t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** Stored text → HTML for the editor (everything escaped, then the three tags made real). */
export function toHtml(text: string): string {
  const inline = (t: string) => esc(t).replace(/&lt;(\/?)([biu])&gt;/g, "<$1$2>");
  let out = "";
  let prevText = false;
  for (const line of text.replace(/\r\n/g, "\n").split("\n")) {
    const l = listLine(line);
    if (l) {
      out += `<${l.tag}>${l.items.map((i) => `<li>${inline(i)}</li>`).join("")}</${l.tag}>`;
      prevText = false;
    } else {
      if (prevText) out += "<br>";
      out += inline(line);
      prevText = true;
    }
  }
  return out;
}

/** A whole line that is a list (`<ul>`/`<ol>` with plain `<li>` items, no nesting); otherwise null and the line stays text. */
export function listLine(line: string): { tag: "ul" | "ol"; items: string[] } | null {
  const m = /^<(ul|ol)>((?:<li>.*?<\/li>)+)<\/\1>$/.exec(line.replace(/\r$/, ""));
  if (!m) return null;
  const items = m[2].slice(4, -5).split("</li><li>");
  if (items.some((i) => /<\/?(li|ul|ol)>/.test(i))) return null;
  return { tag: m[1] as "ul" | "ol", items };
}

type Style = { b: boolean; i: boolean; u: boolean };

/** The editor's DOM → stored text. Block elements and <br> become line breaks; bold/italic/underline by tag or style. */
export function fromNode(root: Node, inLi = false): string {
  const runs: { t: string; s: Style; raw?: boolean }[] = [];
  let afterList = false;
  const walk = (node: Node, s: Style, first: { v: boolean }) => {
    if (node.nodeType === 3) { afterList = false; runs.push({ t: node.textContent ?? "", s }); return; }
    if (node.nodeType !== 1) return;
    const el = node as HTMLElement;
    const tag = el.tagName;
    if (tag === "BR") { if (!afterList) runs.push({ t: "\n", s }); afterList = false; return; }
    if ((tag === "UL" || tag === "OL") && !inLi) {
      const items = Array.from(el.children).filter((c) => c.tagName === "LI")
        .map((li) => fromNode(li, true).replace(/\n+/g, " ").trim());
      if (!first.v && !afterList && runs.length && !/\n$/.test(runs[runs.length - 1].t)) runs.push({ t: "\n", s, raw: true });
      if (items.length) {
        const t = tag.toLowerCase();
        runs.push({ t: `<${t}>${items.map((i) => `<li>${i}</li>`).join("")}</${t}>\n`, s, raw: true });
        afterList = true;
      }
      return;
    }
    const block = tag === "DIV" || tag === "P" || (inLi && tag === "LI");
    if (block && !first.v && !afterList) runs.push({ t: "\n", s });
    if (block) afterList = false;
    const st = el.style;
    const next: Style = {
      b: s.b || tag === "B" || tag === "STRONG" || st?.fontWeight === "bold" || Number(st?.fontWeight) >= 600,
      i: s.i || tag === "I" || tag === "EM" || st?.fontStyle === "italic",
      u: s.u || tag === "U" || (st?.textDecoration ?? "").includes("underline") || (st?.textDecorationLine ?? "").includes("underline"),
    };
    for (const child of Array.from(el.childNodes)) { walk(child, next, first); first.v = false; }
    // a block whose last child is a <br> already ended its line
    if (block && el.lastChild?.nodeName === "BR") runs.pop();
  };
  const first = { v: true };
  for (const child of Array.from(root.childNodes)) { walk(child, { b: false, i: false, u: false }, first); first.v = false; }
  // Runs → text, tags opened and closed per run (the printer pairs them), no tag around line breaks.
  let out = "";
  for (const r of runs) {
    if (r.raw) { out += r.t; continue; }
    const parts = r.t.split("\n");
    parts.forEach((p, n) => {
      if (n > 0) out += "\n";
      if (!p) return;
      let t = p;
      if (r.s.u) t = `<u>${t}</u>`;
      if (r.s.i) t = `<i>${t}</i>`;
      if (r.s.b) t = `<b>${t}</b>`;
      out += t;
    });
  }
  return out.replace(/<\/b><b>/g, "").replace(/<\/i><i>/g, "").replace(/<\/u><u>/g, "").replace(/ /g, " ").replace(/\n+$/, "");
}

/** A letterhead typed before the editor existed: no formatting at all, first line printed bold. Shows it so. */
export function withLegacyBold(text: string): string {
  if (/<\/?[biu]>/.test(text) || !text.trim()) return text;
  const [first, ...rest] = text.split("\n");
  return [first.trim() ? `<b>${first}</b>` : first, ...rest].join("\n");
}

/** Stored text → plain text (the three formatting tags removed, only properly paired ones, as the printer). For previews and search. */
export function plainText(text: string): string {
  let out = text.includes("<li>") ? text.split("\n").map((line) => {
    const l = listLine(line);
    return l ? l.items.map((it, n) => `${l.tag === "ol" ? `${n + 1}.` : "-"} ${it}`).join("\n") : line;
  }).join("\n") : text;
  for (;;) {
    const next = out.replace(/<([biu])>([\s\S]*?)<\/\1>/g, "$2");
    if (next === out) return out;
    out = next;
  }
}
