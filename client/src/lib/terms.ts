// Nutzungsbedingungen (Stefan 2026-12-20): every device has to accept them once before anything else (App.svelte →
// routes/Terms.svelte); Hilfe shows them again. Acceptance is kept per device in localStorage (like the look, lib/theme.ts).
// Changing the text: raise TERMS_VERSION (date of the new text), then every device asks again. Not checked by a lawyer yet.

/** Date of the current text; a device that accepted an older one is asked again. */
export const TERMS_VERSION = "2026-12-29";

export interface TermsSection { title: string; points: string[] }

export const TERMS: TermsSection[] = [
  { title: "1. Anbieter und Geltung", points: [
    "Anbieter von easyPrax ist Stefan Weber (stemiwe), Moissigasse 14, 1220 Wien, Österreich; Kontakt: support@easyprax.at.",
    "Diese Bedingungen gelten für die Nutzung des Programms easyPrax und der Dienste Synchronisierung (Sync) und Video.",
    "easyPrax richtet sich an Psychotherapeut:innen und andere Angehörige von Gesundheitsberufen, die es für ihre berufliche Tätigkeit verwenden.",
    "Mit „Zustimmen“ erklären Sie, diese Bedingungen gelesen zu haben und einzuhalten.",
  ] },
  { title: "2. Testphase und Kosten", points: [
    "easyPrax ist in einer öffentlichen Testphase (Beta). Funktionen können sich jederzeit ändern, wegfallen oder Fehler enthalten.",
    "Das Programm wird unentgeltlich und ohne Anspruch auf bestimmte Funktionen, Fehlerfreiheit oder Weiterentwicklung bereitgestellt. Sync und Video sind bis 28.02.2027 kostenlos.",
    "Kostenpflichtige Pakete gelten nur nach eigener Vereinbarung; ohne diese wird nichts verrechnet.",
  ] },
  { title: "3. Keine Gewähr", points: [
    "easyPrax wird unentgeltlich so bereitgestellt, wie es ist, ohne Zusicherung bestimmter Eigenschaften und ohne Gewähr für Richtigkeit, Vollständigkeit oder Fehlerfreiheit.",
    "Es gibt keine zugesagte Verfügbarkeit von Sync und Video; die Dienste können jederzeit unterbrochen oder beendet werden.",
    "easyPrax ersetzt keine rechtliche, steuerliche, buchhalterische oder fachliche Beratung.",
  ] },
  { title: "4. Ihre Verantwortung", points: [
    "Prüfen Sie sämtliche Ausgaben und Dokumente vor jeder Verwendung, Weitergabe oder Einreichung selbst: insbesondere Rechnungen, Beträge, Umsatzsteuer-, Kilometergeld-, Taggeld- und Finanzberechnungen, Exporte (CSV/Excel/PDF), Mahnungen, Berichte, Anträge, Vorlagen, Diagnosen und Dokumentation.",
    "Lassen Sie steuer- und buchhaltungsrelevante Auswertungen und Exporte vor der Einreichung durch Ihre Steuerberatung prüfen.",
    "Für die Einhaltung Ihrer gesetzlichen und berufsrechtlichen Pflichten sind Sie selbst verantwortlich, z. B. Dokumentations- und Aufbewahrungspflichten, Verschwiegenheit, Steuer- und Rechnungsvorschriften sowie eine allfällige Registrierkassenpflicht (easyPrax ist keine Registrierkasse).",
    "Sie sind Verantwortliche im Sinne der DSGVO für die Daten Ihrer Klient:innen.",
    "Für Sync und Video mit Daten von Klient:innen schließen Sie vorher mit dem Anbieter einen Auftragsverarbeitungsvertrag ab (auf Anfrage an support@easyprax.at).",
    "Schützen Sie Ihre Geräte: Bildschirmsperre, Festplattenverschlüsselung, aktuelle Updates, ein starkes Passwort nur für easyPrax.",
  ] },
  { title: "5. Verschlüsselung und Datenverlust", points: [
    "Die Daten sind Ende-zu-Ende verschlüsselt. Die Schlüssel liegen nur auf Ihren Geräten und auf dem Wiederherstellungsblatt.",
    "Der Anbieter kann Ihre Daten weder lesen noch wiederherstellen.",
    "Ohne entsperrbares Gerät und ohne Wiederherstellungsblatt sind die Daten endgültig verloren. Bewahren Sie das Blatt sicher auf.",
    "Sync ist keine Datensicherung im Sinne einer Garantie. Sorgen Sie für eigene Sicherungen Ihrer Geräte.",
  ] },
  { title: "6. Haftung", points: [
    "Der Anbieter haftet nur für Vorsatz und grobe Fahrlässigkeit. Die Haftung für leichte Fahrlässigkeit ist ausgeschlossen, soweit gesetzlich zulässig.",
    "Ausgeschlossen ist, soweit gesetzlich zulässig, die Haftung für Folgeschäden, entgangenen Gewinn und Datenverlust.",
    "Unberührt bleibt die Haftung für Personenschäden und nach zwingendem Recht.",
  ] },
  { title: "7. Zulässige Nutzung", points: [
    "Nutzen Sie easyPrax nur rechtmäßig und nur für Ihre eigene Praxis.",
    "Angriffe auf die Server, übermäßige Last oder das Umgehen von Schutzmaßnahmen sind verboten.",
    "Bei Verstößen kann der Anbieter den Zugang zu Sync und Video sperren.",
  ] },
  { title: "8. Updates und Ende des Dienstes", points: [
    "easyPrax aktualisiert sich selbst. Veraltete Versionen können vom Sync ausgeschlossen werden.",
    "Sie können die Nutzung jederzeit beenden.",
    "Während der kostenlosen Testphase kann der Anbieter Sync oder Video jederzeit ohne Vorankündigung anpassen, einschränken oder einstellen; bei kostenpflichtigen Paketen gilt die jeweils vereinbarte Frist.",
    "Die Daten auf Ihren Geräten bleiben auch ohne Sync nutzbar.",
  ] },
  { title: "9. Open Source und Marke", points: [
    "Der Quellcode steht unter der GNU Affero General Public License v3.0 (AGPL). Ihre Rechte aus dieser Lizenz bleiben unberührt.",
    "Name und Logo „easyPrax“ gehören dem Anbieter; veränderte Versionen brauchen einen eigenen Namen.",
  ] },
  { title: "10. Änderungen und Schluss", points: [
    "Neue Fassungen dieser Bedingungen zeigt easyPrax beim nächsten Start an; die Nutzung setzt die Zustimmung voraus.",
    "Es gilt österreichisches Recht unter Ausschluss der Verweisungsnormen und des UN-Kaufrechts. Gerichtsstand ist Wien, soweit gesetzlich zulässig.",
    "Ist eine Bestimmung unwirksam, bleiben die übrigen gültig.",
  ] },
];

const KEY = "easyprax.terms";

/** Date this device accepted the current text, or "" when it has not (or accepted an older one).
 *  A later version also counts (test scripts store "9999-12-31"). */
export function acceptedAt(): string {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    return typeof v?.version === "string" && v.version >= TERMS_VERSION && typeof v.at === "string" ? v.at : "";
  } catch { return ""; }
}

/** Records the acceptance on this device. Storage unavailable: asked again next start. */
export function accept(): void {
  try { localStorage.setItem(KEY, JSON.stringify({ version: TERMS_VERSION, at: new Date().toISOString() })); } catch { /* see above */ }
}
