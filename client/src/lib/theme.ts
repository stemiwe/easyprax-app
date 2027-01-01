// Look of the app, per device (localStorage, no core change): one base colour the whole palette is derived from,
// dark mode, and whether help texts show. Applied before the first paint (main.ts) and live when changed.
export const DEFAULT_COLOR = "#4f5f00";
export const PRESETS: [string, string][] = [
  ["Olivgrün", "#4f5f00"], ["Waldgrün", "#1f6b4a"], ["Petrol", "#0f5c6e"], ["Blau", "#1d4a8a"],
  ["Violett", "#5b3a8c"], ["Beere", "#8a2a5b"], ["Terrakotta", "#8a3b1d"], ["Grau", "#41484d"],
];
const KEY = "easyprax.look";

export type Look = { color: string; dark: boolean; help: boolean; spellcheck: boolean; autocorrect: boolean };

export function loadLook(): Look {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    const color = typeof v.color === "string" && /^#[0-9a-f]{6}$/i.test(v.color) ? v.color.toLowerCase() : DEFAULT_COLOR;
    return {
      color,
      dark: v.dark === true,
      help: v.help !== false,
      spellcheck: v.spellcheck !== false,
      autocorrect: v.autocorrect !== false,
    };
  } catch {
    return { color: DEFAULT_COLOR, dark: false, help: true, spellcheck: true, autocorrect: true };
  }
}

export function saveLook(look: Look): void {
  try { localStorage.setItem(KEY, JSON.stringify(look)); } catch { /* storage unavailable: the look just won't persist */ }
  applyLook(look);
}

function hexToHsl(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  const r = ((n >> 16) & 255) / 255, g = ((n >> 8) & 255) / 255, b = (n & 255) / 255;
  const max = Math.max(r, g, b), min = Math.min(r, g, b), l = (max + min) / 2, d = max - min;
  if (d === 0) return [0, 0, l];
  const s = d / (1 - Math.abs(2 * l - 1));
  const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [(h * 60 + 360) % 360, s, l];
}

const hsl = (h: number, s: number, l: number) => `hsl(${Math.round(h)} ${Math.round(s * 100)}% ${Math.round(l * 100)}%)`;

function lum(h: number, s: number, l: number): number {
  const a = s * Math.min(l, 1 - l);
  const f = (n: number) => {
    const k = (n + h / 30) % 12;
    const c = l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * f(0) + 0.7152 * f(8) + 0.0722 * f(4);
}

// Lightness moved until the colour reaches `ratio` contrast against white (dir -1) or near-black (dir +1).
function fit(h: number, s: number, l: number, dir: -1 | 1, ratio: number): number {
  const ref = dir === -1 ? 1 : lum(0, 0, 0.07);
  for (let i = 0; i < 60; i++) {
    const y = lum(h, s, l);
    const c = dir === -1 ? (ref + 0.05) / (y + 0.05) : (y + 0.05) / (ref + 0.05);
    if (c >= ratio) break;
    l += dir * 0.01;
    if (l <= 0.05 || l >= 0.95) break;
  }
  return l;
}

export function palette(color: string, dark: boolean): Record<string, string> {
  const [h, s0] = hexToHsl(color);
  const s = Math.min(s0, 1);
  if (!dark) {
    const l = fit(h, s, hexToHsl(color)[2], -1, 6.5);
    const sb = 0.35 * Math.min(1, 0.4 + s);
    return {
      "--bg": hsl(h, sb, 0.955), "--card": "#fff", "--text": hsl(h, 0.25, 0.1), "--muted": hsl(h, 0.15, 0.25),
      "--line": hsl(h, sb, 0.77), "--line-soft": hsl(h, sb, 0.865), "--accent": hsl(h, s, l), "--accent-dark": hsl(h, s, Math.max(0.1, l - 0.07)),
      "--on-accent": "#fff", "--nav-muted": hsl(h, 0.5, 0.9), "--brand": hsl(h, Math.max(s, 0.6), Math.min(0.45, l + 0.15)),
      "--soft": hsl(h, sb, 0.915), "--head": hsl(h, sb, 0.89),
      "--ok": "#1f6b3f", "--ok-bg": "#e6f2ea", "--err": "#b3261e", "--err-bg": "#fbe9e7", "--warn": "#6e4a00", "--warn-bg": "#fcf1d6",
    };
  }
  // Dark: the accent is a light tone of the hue (dark text on it), surfaces are near-black tints.
  const sd = Math.min(s, 0.55);
  const l = fit(h, Math.max(sd, 0.4), 0.62, +1, 7);
  return {
    "--bg": hsl(h, 0.14, 0.09), "--card": hsl(h, 0.12, 0.135), "--text": hsl(h, 0.12, 0.92), "--muted": hsl(h, 0.08, 0.75),
    "--line": hsl(h, 0.1, 0.3), "--line-soft": hsl(h, 0.1, 0.2), "--accent": hsl(h, Math.max(sd, 0.4), l), "--accent-dark": hsl(h, Math.max(sd, 0.4), Math.max(0.3, l - 0.08)),
    "--on-accent": "#10140a", "--nav-muted": hsl(h, 0.4, 0.18), "--brand": hsl(h, Math.max(sd, 0.5), 0.55),
    "--soft": hsl(h, 0.14, 0.2), "--head": hsl(h, 0.14, 0.19),
    "--ok": "#6fd09a", "--ok-bg": "#16301f", "--err": "#ff9a92", "--err-bg": "#3a1a17", "--warn": "#f0c060", "--warn-bg": "#33290f",
  };
}

const VARS = ["--bg", "--card", "--text", "--muted", "--line", "--line-soft", "--accent", "--accent-dark", "--on-accent", "--nav-muted", "--brand",
  "--soft", "--head", "--ok", "--ok-bg", "--err", "--err-bg", "--warn", "--warn-bg"];

export function applyLook(look: Look): void {
  const root = document.documentElement;
  root.lang = "de-AT";
  root.dataset.theme = look.dark ? "dark" : "light";
  root.dataset.help = look.help ? "on" : "off";
  if (document.body) {
    document.body.spellcheck = look.spellcheck;
    document.body.setAttribute("spellcheck", look.spellcheck ? "true" : "false");
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent("easyprax-look", { detail: look }));
  }
  // The default light look is the plain stylesheet; anything else sets the derived variables inline.
  if (!look.dark && look.color === DEFAULT_COLOR) {
    for (const v of VARS) root.style.removeProperty(v);
    return;
  }
  const p = palette(look.color, look.dark);
  for (const v of VARS) root.style.setProperty(v, p[v]);
}
