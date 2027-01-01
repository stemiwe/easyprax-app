// Search index for Einstellungen (Settings.svelte): covers every settings page, tab, section and individual setting.

export interface SettingEntry {
  path: string;
  section: string;
  title: string;
  keywords: string;
}

export const SETTINGS_INDEX: SettingEntry[] = [
  // Allgemein
  { path: "/einstellungen/praxis", section: "Allgemein → Praxis", title: "Praxisname, Briefkopf, Status, Psychotherapiemethode", keywords: "name briefkopf eintragungsvermerk ausbildung supervision methode adresse bezeichnung klient patient logo stempel unterschrift ausrichtung" },
  { path: "/einstellungen/klientenfelder", section: "Allgemein → Zusatzfelder", title: "Eigene Zusatzfelder für Klient:innen / Patient:innen", keywords: "zusatzfelder felder notfallkontakt zuweiser einzeilig mehrzeilig" },
  { path: "/einstellungen/versand", section: "Allgemein → E-Mail", title: "E-Mail-Versand (SMTP), Auto-Erkennung, Signatur, Protokoll", keywords: "email e-mail smtp mailserver port starttls tls benutzername passwort absender kopie bcc signatur testmail protokoll auto detect erkennen" },
  { path: "/einstellungen/geraete", section: "Allgemein → Geräte und Synchronisierung", title: "Sync-Server, Geräte koppeln, Schlüssel erneuern, Bereinigen", keywords: "sync synchronisierung server zugangscode gerät koppeln qr code entfernen widerrufen schlüssel erneuern bereinigen art 17" },
  { path: "/einstellungen/sicherheit", section: "Allgemein → Sicherheit", title: "Automatisch sperren, Passwort ändern, Geräteverschlüsselung", keywords: "sicherheit sperren auto-lock minuten passwort ändern festplatte verschlüsselung bitlocker luks swap" },
  { path: "/einstellungen/import", section: "Allgemein → Datenimport", title: "Datenimport aus Excel / CSV und Word-Dateien (.docx)", keywords: "import csv excel tabelle word docx klienten sitzungen rechnungen überschreiben" },
  { path: "/einstellungen/export", section: "Allgemein → Export & Sicherung", title: "Verschlüsselte Sicherung (.easyprax), Erinnerung, ZIP-Export", keywords: "export sicherung backup easyprax zip dsgvo erinnerung warnung wöchentlich tage wiederherstellung" },
  { path: "/einstellungen/loeschen", section: "Allgemein → Daten löschen", title: "Alle Daten oder Einstellungen zurücksetzen", keywords: "löschen zurücksetzen wipe alles löschen" },
  { path: "/einstellungen/oberflaeche", section: "Allgemein → Oberfläche", title: "Farbe, Darkmode, Hilfetexte, Rechtschreibprüfung, Autokorrektur, Zeilen pro Seite", keywords: "oberfläche farbe theme darkmode dunkel hilfetexte rechtschreibung rechtschreibprüfung spellcheck autokorrektur autocorrect automatische korrektur zeilen pro seite pagination" },
  { path: "/einstellungen/ueber", section: "Allgemein → Über", title: "Version, Updates suchen, Testversionen (rc), Website", keywords: "über version update aktualisieren kanal rc testversionen website" },
  // Sitzungen
  { path: "/einstellungen/sitzungen", section: "Sitzungen → Sitzungsfelder", title: "Sitzungsfelder (Text & Mehrfachauswahl), Pflichtfelder, Zeilen", keywords: "sitzungsfelder notizfelder überschrift auswahl select2 mehrfachauswahl optionen öffentlich pflichtfeld zeilen" },
  { path: "/einstellungen/sitzungen/arten", section: "Sitzungen → Dienstleistungen", title: "Dienstleistungen, Kürzel, Honorar, USt, Zusatztext", keywords: "dienstleistungen arten kürzel bezeichnung zählt als sitzung behandlung krankenkassa diagnose betrag honorar ust zusatztext" },
  { path: "/einstellungen/sitzungen/dauer", section: "Sitzungen → Sitzungsdauer", title: "Sitzungsdauer, Einheiten, Minuten, eigenes Honorar", keywords: "dauer einheiten minuten pro einheit honorar spalte sitzungsliste" },
  { path: "/einstellungen/sitzungen/diktat", section: "Sitzungen → Diktat", title: "Spracherkennung / Diktat (Whisper-Modell)", keywords: "diktat mikrofon sprache whisper modell herunterladen" },
  // Rechnungen
  { path: "/einstellungen/rechnungen", section: "Rechnungen → Rechnungen", title: "Honorar, Bankverbindung (IBAN), Schrift, Zahlungsziel, QR-Code, USt", keywords: "rechnungen standardhonorar bankverbindung kontoinhaber iban bic schrift zahlungstext überweisung bar zusatztext zahlungsziel tage text anzeigen qr-code girocode diagnose passwort vorlage uid umsatzsteuer ust" },
  { path: "/einstellungen/rechnungen/zahlungserinnerungen", section: "Rechnungen → Zahlungserinnerungen", title: "Zahlungsfrist, Mahngebühr, PDF-Anhang und Standardtexte", keywords: "zahlungserinnerungen mahnungen mahnwesen mahnfrist mahngebühr anhang originalrechnung pdf text erinnerung" },
  { path: "/einstellungen/rechnungen/vorlagen", section: "Rechnungen → E-Mail-Vorlagen", title: "E-Mail-Vorlagen für Rechnungen & Zahlungserinnerungen (Sie / Du)", keywords: "vorlagen e-mail typ rechnung zahlungserinnerung mahnung betreff text du-form anrede standardvorlage barzahlung" },
  // Optional modules & reports
  { path: "/einstellungen/kalender", section: "Kalender", title: "Kalender verwenden (ein/aus)", keywords: "kalender termine serientermine erinnerungen ics videolinks verwenden aktivieren" },
  { path: "/einstellungen/finanzen", section: "Finanzen", title: "Finanzen verwenden, Kategorien, Kilometergeld, Taggeld", keywords: "finanzen verwenden aktivieren buchungskategorien ausgaben einnahmen kilometergeld fahrtenbuch taggeld reisekosten ust excel" },
  { path: "/einstellungen/berichte", section: "Berichte & Anträge", title: "Berichtsvorlagen, Blankoformulare (PDF), Antrags-Erinnerungen", keywords: "berichte anträge vorlagen zeitbestätigung behandlungsbestätigung befund blankoformulare krankenkasse kontingent erinnerungen bewilligungsfrei" },
  { path: "/einstellungen/supervisionen", section: "Supervisionen", title: "Supervisionen verwenden, Zielstunden und Zeitraum", keywords: "supervisionen verwenden stunden ziel zeitraum pro jahr jahre eigener zeitraum datum ausbildung" },
  { path: "/einstellungen/ausbildungen", section: "Ausbildungen", title: "Ausbildungen verwenden, benötigte ECTS und Frist", keywords: "ausbildungen verwenden ects ziel frist datum zählen ab" },
];

export function searchSettings(query: string): SettingEntry[] {
  const tokens = query.trim().toLocaleLowerCase("de").split(/\s+/).filter(Boolean);
  if (!tokens.length) return [];
  return SETTINGS_INDEX.filter((entry) => {
    const hay = `${entry.section} ${entry.title} ${entry.keywords}`.toLocaleLowerCase("de");
    return tokens.every((t) => hay.includes(t));
  });
}
