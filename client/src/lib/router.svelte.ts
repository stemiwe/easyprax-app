// A tiny hash router: "#/klienten/<id>/bearbeiten?sitzung=<id>". Only ids and tab names ever go into the URL.

function parse(hash: string): { parts: string[]; query: URLSearchParams } {
  const raw = hash.replace(/^#\/?/, "");
  const [path, search = ""] = raw.split("?");
  return { parts: path.split("/").filter(Boolean).map(decodeURIComponent), query: new URLSearchParams(search) };
}

const first = typeof location !== "undefined" ? parse(location.hash) : parse("");
export const route = $state<{ parts: string[]; query: URLSearchParams; key: number }>({ ...first, key: 0 });

// The pages visited in this window, for the "Zurück" button (Stefan 2026-12-14): a hash change to the page before
// the current one counts as going back, anything else as a new page.
const visited: string[] = typeof location !== "undefined" ? [location.hash] : [];
export const nav = $state({ canBack: false });

function track(replace: boolean): void {
  const h = location.hash;
  if (replace) visited[visited.length - 1] = h;
  else if (visited.length > 1 && visited[visited.length - 2] === h) visited.pop();
  else if (visited[visited.length - 1] !== h) visited.push(h);
  nav.canBack = visited.length > 1;
}

/** Back to the page before, like the browser's back button. */
export function back(): void {
  if (nav.canBack) history.back();
}

function sync(replace = false): void {
  track(replace);
  const next = parse(location.hash);
  route.parts = next.parts;
  route.query = next.query;
  route.key += 1;
}

if (typeof window !== "undefined") window.addEventListener("hashchange", () => sync());

/** Go to a path like "/klienten/abc"; `replace` keeps the page out of the history. */
export function go(path: string, replace = false): void {
  const hash = `#${path}`;
  if (location.hash === hash) return;
  if (replace) {
    history.replaceState(null, "", hash);
    sync(true);
  } else location.hash = hash;
}

export function href(path: string): string {
  return `#${path}`;
}
