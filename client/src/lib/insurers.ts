// Austrian health insurers for the client form (Stefan 2026-12-17): the three social insurance carriers and the 15
// Krankenfürsorgeanstalten of provinces and towns (list: de.wikipedia.org "Kranken- und Unfallfürsorgeanstalt", 2026-12).
// `value` is what the client record stores (free text in the core); anything not listed here shows as "Andere".
export interface Insurer { value: string; name: string }

export const CARRIERS: Insurer[] = [
  { value: "ÖGK", name: "Österreichische Gesundheitskasse" },
  { value: "BVAEB", name: "öffentlich Bedienstete, Eisenbahnen und Bergbau" },
  { value: "SVS", name: "Sozialversicherung der Selbständigen" },
];

export const KFAS: Insurer[] = [
  { value: "KFA Wien", name: "Bedienstete der Stadt Wien" },
  { value: "KFA Baden", name: "Beamte der Stadtgemeinde Baden" },
  { value: "KFA Graz", name: "Beamte der Stadt Graz" },
  { value: "KFA Hallein", name: "Beamte der Stadtgemeinde Hallein" },
  { value: "KFA Linz", name: "Beamte der Stadt Linz" },
  { value: "KFA Salzburg", name: "Magistratsbeamte der Stadt Salzburg" },
  { value: "KFA Steyr", name: "Beamte des Magistrats Steyr" },
  { value: "KFA Villach", name: "Beamte der Stadt Villach" },
  { value: "KFA Wels", name: "Beamte der Stadt Wels" },
  { value: "KFG OÖ", name: "oö. Gemeinden" },
  { value: "KFL OÖ", name: "oö. Landesbedienstete" },
  { value: "LKUF OÖ", name: "oö. Lehrer:innen" },
  { value: "KUF Tirol Gemeindebeamte", name: "" },
  { value: "KUF Tirol Landesbeamte", name: "" },
  { value: "KUF Tirol Landeslehrer", name: "" },
];

const known = new Set([...CARRIERS, ...KFAS].map((i) => i.value));
export const isKnownInsurer = (value: string): boolean => known.has(value.trim());
export const insurerLabel = (i: Insurer): string => (i.name ? `${i.value} – ${i.name}` : i.value);
