// The variables of mail templates and invoice texts, as documented in the Django app (praxis/texts.py). Only the
// ones milestone 1 can fill are listed; the core replaces them, the UI only shows the list and checks names.

export const VARIABLES: [name: string, meaning: string, example: string][] = [
  ["anrede", "Anrede: eigener Anrede-Text (Klient:in), sonst aus Geschlecht und Vorlage (Sie / Du)", "Sehr geehrte Frau Muster"],
  ["name", "voller Name mit Titel", "Mag. Nina Muster"],
  ["vorname", "Vorname", "Nina"],
  ["nachname", "Nachname", "Muster"],
  ["rechnungsnummer", "Rechnungsnummer (auch ${nummer})", "2026001"],
  ["datum", "Rechnungsdatum", "05.01.2026"],
  ["betrag", "Rechnungsbetrag", "80,00 €"],
  ["zahlungsmittel", "Zahlungsart", "Überweisung"],
  ["faellig", "Fälligkeitsdatum (leer bei Bar- und Kartenzahlung)", "19.01.2026"],
  ["praxis", "Name der Praxis", "Praxis Muster"],
  ["mahngebuehr", "Mahngebühr (bei Zahlungserinnerungen / Mahnungen)", "5,00 €"],
  ["gesamtbetrag", "Rechnungsbetrag inkl. Mahngebühr (bei Zahlungserinnerungen / Mahnungen)", "85,00 €"],
  ["neue_frist", "Neue Zahlungsfrist (bei Zahlungserinnerungen / Mahnungen)", "02.02.2026"],
  ["mahnstufe", "Bezeichnung der Stufe (Zahlungserinnerung, 1. Mahnung, 2. Mahnung)", "Zahlungserinnerung"],
];
export const NAMES = new Set([...VARIABLES.map((v) => v[0]), "nummer"]);

export const MAIL_TEMPLATE_KINDS: Record<string, string> = {
  invoice: "Rechnung",
  reminder_1: "Zahlungserinnerung",
  reminder_2: "1. Mahnung",
  reminder_3: "2. Mahnung",
};

export const PASSWORD_VARIABLES: [name: string, meaning: string, example: string][] = [
  ["vorname", "Vorname", "Nina"],
  ["nachname", "Nachname", "Muster"],
  ["initialen", "Initialen", "NM"],
  ["kuerzel", "Kürzel wie im alten Excel (je 2 Buchstaben)", "NiMu"],
  ["geburtsdatum", "Geburtsdatum TTMMJJJJ", "05031990"],
  ["geburtsjahr", "Geburtsjahr", "1990"],
  ["beginnjahr", "Jahr des Therapiebeginns", "2025"],
  ["zufall", "4 zufällige Zeichen", "k7mp"],
  ["woerter", "4 zufällige Wörter (ca. 52 Bit)", "Tisch-Wolke-Birne-Hafen"],
];
export const PASSWORD_NAMES = new Set(PASSWORD_VARIABLES.map((v) => v[0]));

const VAR = /\$\{([A-Za-z_]+)\}/g;
const OLD = /(?<![${])\{([A-Za-z_]+)\}(?!\})/g; // {anrede}: the form the mail templates started with

/** Variable names used in `text` that do not exist (for form validation). */
export function unknownVariables(text: string, known: Set<string> = NAMES, oldForm = true): string[] {
  const names = new Set<string>();
  for (const m of text.matchAll(VAR)) names.add(m[1]);
  if (oldForm) for (const m of text.matchAll(OLD)) names.add(m[1]);
  return [...names].filter((n) => !known.has(n)).sort();
}

/** `text` with ${name} (and, in mail templates, the older {name}) replaced; anything else is left alone. */
export function fill(text: string, values: Record<string, string>, oldForm = true): string {
  const sub = (all: string, name: string) => (name in values ? values[name] : all);
  const out = text.replace(VAR, sub);
  return oldForm ? out.replace(OLD, sub) : out;
}

export const INVOICE_KINDS: Record<string, string> = {
  T: "Psychotherapie",
  E: "Erstgespräch (Information und Orientierung)",
  A: "Ausfallhonorar",
};
export const PAYMENT_METHODS: Record<string, string> = { U: "Überweisung", B: "Bar", K: "Karte" };
export const GENDERS: Record<string, string> = { F: "Frau", M: "Herr", N: "neutral" };
export const ICD_CODE = /^[A-Z][0-9]{2}(\.[0-9A-Z]{1,2})?[!*+]?$/;

/** "f32.1; F41.1" -> { value: "F32.1, F41.1" } or { error } as the Django form says it. */
export function cleanIcd(value: string): { value: string; error: string } {
  const codes: string[] = [];
  for (const code of value.toUpperCase().split(/[,;\s]+/)) {
    if (!code) continue;
    if (!ICD_CODE.test(code)) return { value, error: `„${code}“ ist kein ICD-10-Code (z. B. F32.1).` };
    if (!codes.includes(code)) codes.push(code);
  }
  return { value: codes.join(", "), error: "" };
}

/** "Nina", "Muster" → "NiMu" (2 + 2 letters, as in the old Excel workbook). */
export function derivedKuerzel(first: string, last: string): string {
  const take = (x: string) => [...x.trim()].filter((ch) => /[\p{L}\p{N}]/u.test(ch)).slice(0, 2).join("");
  return take(first) + take(last);
}
