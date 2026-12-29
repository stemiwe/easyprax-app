// Turns settings references in user-facing error/status messages into direct clickable routes.
// Example: "Der E-Mail-Versand ist noch nicht eingerichtet (Einstellungen → E-Mail)."
// -> [{ text: "Der E-Mail-Versand ist noch nicht eingerichtet (" }, { text: "Einstellungen → E-Mail", path: "/einstellungen/versand" }, { text: ")." }]

export interface MessagePart {
  text: string;
  path?: string;
}

const ROUTE_RULES: [RegExp, string][] = [
  [/e-?mail-?vorlagen|vorlagen/i, "/einstellungen/rechnungen/vorlagen"],
  [/e-?mail|smtp|versand|mailserver|absender/i, "/einstellungen/versand"],
  [/dienstleistung|sitzungsart/i, "/einstellungen/sitzungen/arten"],
  [/sitzungsfeld/i, "/einstellungen/sitzungen"],
  [/sitzungsdauer|dauer/i, "/einstellungen/sitzungen/dauer"],
  [/diktat/i, "/einstellungen/sitzungen/diktat"],
  [/sitzung/i, "/einstellungen/sitzungen"],
  [/rechnung|bankverbindung|iban|zahlungsziel|briefpapier|mahn/i, "/einstellungen/rechnungen"],
  [/gerät|sync/i, "/einstellungen/geraete"],
  [/sicherheit|verschlüsselung|sperr/i, "/einstellungen/sicherheit"],
  [/import/i, "/einstellungen/import"],
  [/export|sicherung|backup/i, "/einstellungen/export"],
  [/löschen/i, "/einstellungen/loeschen"],
  [/oberfläche|darstellung|rechtschreib/i, "/einstellungen/oberflaeche"],
  [/über|update/i, "/einstellungen/ueber"],
  [/zusatzfeld/i, "/einstellungen/klientenfelder"],
  [/kalender/i, "/einstellungen/kalender"],
  [/finanz|kilometergeld|taggeld|kategorie/i, "/einstellungen/finanzen"],
  [/bericht|antrag|anträge|formular/i, "/einstellungen/berichte"],
  [/supervision/i, "/einstellungen/supervisionen"],
  [/ausbildung|ects/i, "/einstellungen/ausbildungen"],
  [/praxis|logo|stempel|briefkopf/i, "/einstellungen/praxis"],
];

export function resolveSettingsPath(phrase: string): string {
  for (const [re, path] of ROUTE_RULES) {
    if (re.test(phrase)) return path;
  }
  return "/einstellungen/praxis";
}

// Matches "Einstellungen → Foo → Bar" or "Einstellungen -> Foo" or standalone "(Einstellungen)"
const SETTINGS_RE = /Einstellungen(?:\s*(?:→|->)\s*(?:(?!->)[A-Za-zÄÖÜäöüß0-9 &/-])+)*/g;

const FALLBACK_HINTS: [RegExp, string, string][] = [
  [/\b(?:smtp|mailserver|absender-adresse|e-mail-versand)\b/i, "Einstellungen → E-Mail", "/einstellungen/versand"],
  [/\b(?:sync-server|synchronisierung)\b/i, "Einstellungen → Geräte und Synchronisierung", "/einstellungen/geraete"],
  [/\b(?:iban|bic|bankverbindung|briefpapier)\b/i, "Einstellungen → Rechnungen", "/einstellungen/rechnungen"],
];

export function linkifySettings(text: string): MessagePart[] {
  const parts: MessagePart[] = [];
  let last = 0;
  let linked = false;
  for (const m of text.matchAll(SETTINGS_RE)) {
    const start = m.index ?? 0;
    const raw = m[0].replace(/[\s.,;:!?]+$/, "");
    if (!raw) continue;
    if (start > last) parts.push({ text: text.slice(last, start) });
    parts.push({ text: raw, path: resolveSettingsPath(raw) });
    last = start + raw.length;
    linked = true;
  }
  if (last < text.length) parts.push({ text: text.slice(last) });
  if (!linked) {
    for (const [re, label, path] of FALLBACK_HINTS) {
      if (re.test(text)) {
        parts.push({ text: " (" }, { text: label, path }, { text: ")" });
        break;
      }
    }
  }
  return parts.length ? parts : [{ text }];
}
