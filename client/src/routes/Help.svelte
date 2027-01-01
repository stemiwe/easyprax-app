<script lang="ts">
  // Help: the whole system explained (Stefan 2026-12-08). Hash routing, so the table of contents scrolls
  // with scrollIntoView instead of href="#id". Keep in step with the UI when a page changes.
  import { href } from "../lib/router.svelte";
  import { call } from "../lib/api";
  import { errorText, term, toast } from "../lib/state.svelte";
  import { restartTour } from "../lib/tour.svelte";
  import { acceptedAt } from "../lib/terms";
  import { formatDateTime } from "../lib/format";
  import TermsText from "../lib/components/TermsText.svelte";

  const SECTIONS: [id: string, title: string][] = [
    ["start", "Erste Schritte"],
    ["uebersicht", "Dashboard und To-dos"],
    ["klienten", term("Klient:innen")],
    ["kalender", "Kalender und Videotermine (optional)"],
    ["sitzungen", "Sitzungen"],
    ["berichte", "Berichte & Kassenanträge"],
    ["rechnungen", "Rechnungen"],
    ["finanzen", "Finanzen (optional)"],
    ["module", "Supervisionen und Ausbildungen (optional)"],
    ["statistiken", "Statistiken (im Dashboard)"],
    ["einstellungen", "Einstellungen"],
    ["export", "Export und Sicherung"],
    ["oberflaeche", "Oberfläche (Farben, Darkmode, Hilfetexte)"],
    ["sicherheit", "Sicherheit und Datenschutz"],
    ["faq", "Häufige Fragen"],
    ["nutzungsbedingungen", "Nutzungsbedingungen"],
  ];

  // The shell hands the fixed address to the mail program (a plain mailto link does nothing in the app window).
  async function writeSupport(): Promise<void> {
    try { await call("open_support", {}); } catch (e) { toast(errorText(e), "error"); }
  }

  function jump(id: string): void {
    document.getElementById(`hilfe-${id}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
  }
</script>

<h1>Hilfe</h1>
<p class="muted">Hier ist die ganze Anwendung erklärt, von der Einrichtung bis zur Sicherheit. <a href={href("/einstellungen/ueber")}>Über easyPrax (Version &amp; Updates)</a></p>

<div class="card contact">
  <h2>Fragen oder Probleme?</h2>
  <ul>
    <li>Bei offenen Fragen und bei allem anderen rund um die IT, auch zu anderen Diensten: <button type="button" class="link" onclick={writeSupport}>support@easyprax.at</button></li>
    <li>Öffnet sich kein Mailprogramm, schreiben Sie an diese Adresse von Hand.</li>
    <li>Schreiben Sie keine Namen oder Inhalte von {term("Klient:innen")} in die Mail.</li>
  </ul>
  <p class="acts">
    <a href={href("/einstellungen/ueber")} class="btn secondary">Über easyPrax (Version &amp; Updates)</a>
    <button type="button" class="btn secondary" onclick={restartTour}>Tour neu starten</button>
  </p>
</div>

<nav class="card toc" aria-label="Inhaltsverzeichnis">
  <h2>Inhalt</h2>
  <ol>
    {#each SECTIONS as [id, title] (id)}
      <li><button type="button" class="link" onclick={() => jump(id)}>{title}</button></li>
    {/each}
  </ol>
</nav>

<section class="card help" id="hilfe-start">
  <h2>Erste Schritte</h2>
  <h3>Praxis einrichten</h3>
  <ul>
    <li>Beim ersten Start gibt es vier Wege: neue Praxis einrichten, ein Gerät zu einer bestehenden Praxis hinzufügen, mit dem Wiederherstellungsschlüssel einrichten oder aus einer Sicherungsdatei (.easyprax) wiederherstellen.</li>
    <li>Neue Praxis: Praxisname, Gerätename und ein Passwort eingeben. Beim Passwort hilft die Anzeige der Stärke; wählen Sie ein langes, nur dafür verwendetes Passwort.</li>
    <li>Optional: ein Zugangscode für den Sync-Server und die Adresse des Servers. Ohne Zugangscode lässt sich eine neue Praxis dort nicht anlegen.</li>
    <li>Danach erzeugt easyPrax die Schlüssel der Praxis. Das dauert einen Moment.</li>
  </ul>
  <h3>Wiederherstellungsschlüssel</h3>
  <ul>
    <li>Am Ende der Einrichtung erscheint der Wiederherstellungsschlüssel (Gruppen aus je vier Zeichen). Drucken Sie das Wiederherstellungsblatt aus und bewahren Sie es sicher auf, getrennt vom Computer.</li>
    <li>Zur Kontrolle fragt easyPrax zwei Gruppen davon ab. Erst dann ist die Einrichtung abgeschlossen.</li>
    <li>Das Blatt ist der einzige Weg zurück, wenn alle Geräte verloren gehen oder das Passwort vergessen wird. Es wird später nicht noch einmal angezeigt.</li>
    <li>Wurde die Einrichtung vorher unterbrochen, bleibt nur „Einrichtung neu beginnen“.</li>
  </ul>
  <h3>Entsperren und Sperren</h3>
  <ul>
    <li>Bei jedem Start fragt easyPrax nach dem Passwort dieses Geräts. Das Entsperren dauert etwa eine Sekunde.</li>
    <li>Oben in der Leiste sperrt „Sperren“ die Anwendung sofort: Die Schlüssel werden aus dem Arbeitsspeicher gelöscht.</li>
    <li>Automatisch sperrt easyPrax nach einer einstellbaren Zeit ohne Eingabe (Einstellungen → Sicherheit).</li>
    <li>Jedes Gerät hat sein eigenes Passwort. Es gilt nur dort.</li>
  </ul>
  <h3>Weitere Geräte und Wiederherstellung</h3>
  <ul>
    <li>Weiteres Gerät: auf dem neuen Gerät „Gerät zu bestehender Praxis hinzufügen“ wählen, am alten Gerät unter Einstellungen → Geräte und Synchronisierung „Gerät hinzufügen“. Siehe <button type="button" class="link" onclick={() => jump("sicherheit")}>Geräte koppeln</button>.</li>
    <li>Alle Geräte weg: auf einem neuen Gerät „Mit Wiederherstellungsschlüssel einrichten“ wählen und den Schlüssel vom Blatt eintippen. Die Daten kommen vom Sync-Server zurück.</li>
  </ul>
  <h3>Aufbau der Anwendung</h3>
  <ul>
    <li>Aktionsknöpfe (z. B. „Speichern“, „Neue Sitzung“, „Neue Rechnung“, „Bearbeiten“, „Neu“) bleiben mit Symbolen in einer fixierten Leiste am unteren Rand des Fensters sichtbar.</li>
    <li>Hauptmenü: Dashboard, {term("Klient:innen")}, Sitzungen, Rechnungen, Einstellungen, Hilfe (sowie optional Kalender, Finanzen, Supervisionen und Ausbildungen, wenn in den Einstellungen eingeschaltet). Jeder Punkt hat einen unterstrichenen Buchstaben: Alt + dieser Buchstabe öffnet ihn (auch in einem Eingabefeld); F1 öffnet die Hilfe.</li>
    <li>Die Listen {term("Klient:innen")}, Sitzungen, Rechnungen und Finanzen haben oben rechts ein Zahnrad: Es führt zu den Einstellungen, die zu diesem Bereich gehören.</li>
    <li>Der Punkt neben „Sperren“ zeigt den Stand der Synchronisierung.</li>
  </ul>
</section>

<section class="card help" id="hilfe-uebersicht">
  <h2>Dashboard und To-dos</h2>
  <ul>
    <li>Oben vier Kacheln: aktive {term("Klient:innen")}, offene Rechnungen mit Summe, überfällige Rechnungen und Sitzungen ohne Rechnung. Ein Klick öffnet die passende Liste.</li>
    <li>Heute im Kalender: zeigt heutige Termine mit direktem Link zum Dokumentieren und, falls für morgen Termine mit E-Mail-Adresse anstehen, den Knopf „Erinnerungen für morgen senden“.</li>
    <li>To-dos: Kassenanträge &amp; Kontingente (fälliger Erst- oder Folgeantrag, ablaufende Bewilligung, offener Antrag ohne Bescheid), vergangene Termine ohne Sitzung, Sitzungen ohne Rechnung, unvollständig dokumentierte Sitzungen (ein Pflichtfeld ist leer), überfällige Rechnungen und Rechnungen, deren E-Mail nicht verschickt werden konnte. Ist nichts davon offen, steht dort „Nichts zu tun“.</li>
    <li>„Wöchentliche Sicherung fällig“ erinnert daran, eine verschlüsselte Sicherungsdatei (.easyprax) unter Einstellungen → Export &amp; Sicherung zu erstellen.</li>
    <li>„Aufbewahrungsfrist abgelaufen“ erscheint, sobald die letzte Sitzung einer Person mindestens 10 Jahre her ist (siehe „Daten vernichten“).</li>
    <li>Darunter die Tabelle der offenen Rechnungen und die Statistiken (siehe unten).</li>
    <li>Die Tour für neue Praxen startet einmal nach der Einrichtung; in der Hilfe lässt sie sich neu starten.</li>
    <li>Die letzte Zeile zeigt die Synchronisierung: aus, nicht erreichbar oder Anzahl der Geräte mit Zeitpunkt des letzten Abgleichs und Zahl ausstehender Änderungen.</li>
    <li>Hinweis zur Geräteverschlüsselung: Prüft easyPrax die Festplatte und findet etwas Unverschlüsseltes, erscheint hier eine Warnung. Mit „Verstanden“ blendet sie sich aus und kommt nach 30 Tagen wieder.</li>
  </ul>
</section>

<section class="card help" id="hilfe-klienten">
  <h2>{term("Klient:innen")}</h2>
  <h3>Anlegen und bearbeiten</h3>
  <ul>
    <li>Neuer Eintrag über „Neu“ in der Liste. Pflicht sind Vor- und Nachname; alles andere ist freiwillig.</li>
    <li>Das Formular ist in Abschnitte geteilt: Stammdaten (zuoberst das Kürzel), Therapiedaten (Beginn, Abgeschlossen, ICD-10-Diagnosen), E-Mail, Rechnungseinstellungen und Kommentar.</li>
    <li>Kommentar: eine interne Notiz. In der Liste erscheint dann neben dem Nachnamen ein Symbol; der Text zeigt sich beim Darüberfahren.</li>
    <li>Titel (vorne, hinten), Anrede, E-Mail, Adresse, Telefon, Geburtsdatum, Krankenkasse und ICD-10-Diagnose(n).</li>
    <li>SVNR: nur die ersten 4 Stellen eingeben; Detailansicht und Rechnung ergänzen das Geburtsdatum (z. B. 1234 050390).</li>
    <li>Krankenkasse: aus der Liste wählen (ÖGK, BVAEB, SVS, Krankenfürsorgeanstalten). Fehlt sie, „Andere …“ wählen und den Namen eintippen.</li>
    <li>Anrede (Frau, Herr, neutral) bestimmt die Anrede in E-Mails. Ein eigener Anrede-Text hat Vorrang. Beides wirkt über die Variable <code>{"${anrede}"}</code>.</li>
    <li>Honorar pro Einheit: leer = Standardhonorar aus Einstellungen → Rechnungen. Ändert sich das Standardhonorar, ändert sich das Honorar aller ohne eigenen Betrag.</li>
    <li>Diagnose auf Rechnungen: leer = Standard der Praxis, sonst „angeben“ oder „nicht angeben“ für diese Person.</li>
    <li>E-Mail-Vorlage: leer = Standardvorlage der Praxis.</li>
    <li>„zahlt bar“ stellt neue Rechnungen dieser Person auf Barzahlung.</li>
    <li>Passwort für Rechnungen: Damit wird das PDF im E-Mail-Anhang verschlüsselt. Neue Einträge bekommen es aus der Vorlage unter Einstellungen → Rechnungen.</li>
  </ul>
  <h3>Kürzel</h3>
  <ul>
    <li>Das Kürzel dient anonymisierten Listen und dem Datenimport (Zuordnung von Sitzungen und Rechnungen).</li>
    <li>Leer = zwei Buchstaben Vorname plus zwei Buchstaben Nachname (z. B. NiMu). Ist es schon vergeben, warnt easyPrax; für den Import sollte es eindeutig sein.</li>
  </ul>
  <h3>Beginn und Abgeschlossen</h3>
  <ul>
    <li>Der Beginn der Therapie ergibt sich aus der ersten Sitzung, die als Behandlung zählt.</li>
    <li>„Abgeschlossen“ kennzeichnet beendete Behandlungen. Sie stehen nur unter „abgeschlossene“ und „alle“ (grau). Das Ende ist die letzte Sitzung.</li>
    <li>In der Liste lässt sich das mit dem Archiv-Symbol der Zeile ein- und ausschalten.</li>
  </ul>
  <h3>Übersicht und Dateien</h3>
  <ul>
    <li>Die Detailansicht zeigt Sitzungen, Rechnungen und Dateien dieser Person. Die Tabellen der Sitzungen und Rechnungen haben dieselben Spalten und Knöpfe wie die Listen Sitzungen und Rechnungen.</li>
    <li>Rechnungs-Passwort: „Anzeigen“ blendet es ein, „Verbergen“ wieder aus.</li>
    <li>„Sitzungsprotokolle“ erstellt ein PDF mit allen Sitzungsnotizen der Person, älteste zuerst: wahlweise mit allen Feldern oder nur mit den öffentlichen (siehe Sitzungsfelder). Das PDF wird nicht gespeichert, bis Sie „PDF speichern“ wählen; die gespeicherte Datei ist nicht verschlüsselt.</li>
    <li>Dateien (mehrere auf einmal, je bis 20 MB) werden verschlüsselt gespeichert und mit den anderen Geräten synchronisiert. Sie erscheinen sowohl in der Übersicht als auch beim Bearbeiten und lassen sich jeweils mit einem eigenen Label versehen (z. B. „Ärztliche Bestätigung“, „Befund“, „Überweisung“). Zum Öffnen speichern Sie sie unter einem Namen; die gespeicherte Kopie ist dann nicht mehr geschützt.</li>
  </ul>
  <h3>Daten vernichten (nach 10 Jahren)</h3>
  <ul>
    <li>Die Dokumentation ist 10 Jahre nach der letzten Sitzung zu vernichten. Das Dashboard erinnert daran; bei der Person erscheint dann „Daten vernichten …“.</li>
    <li>Auch die letzte Rechnung muss 10 Jahre her sein. Vor Ablauf der Frist gibt es den Knopf nicht.</li>
    <li>Vernichtet werden alle Stammdaten, alle Sitzungen, alle Dateien, Rechnungsentwürfe, die Rechnungs-PDFs mit früheren Fassungen und die Einträge im E-Mail-Protokoll.</li>
    <li>Abgeschlossene Rechnungen bleiben anonymisiert für die Buchhaltung: Nummer, Datum, Dienstleistung, Einheiten, Betrag und Zahlung. In Listen steht „anonymisiert“.</li>
    <li>Eine Supervision zu einer vernichteten Sitzung bleibt, ohne Verbindung zur Sitzung.</li>
    <li>Das lässt sich nicht rückgängig machen. Andere Geräte vernichten die Daten bei ihrer nächsten Synchronisierung (Versionen vor 0.3 erst nach dem Update).</li>
    <li>Mit Synchronisierung ist dafür eine Verbindung zum Server nötig.</li>
    <li>Auf dem Sync-Server werden ältere Pakete durch die automatische Server-Bereinigung mit bereinigt.</li>
    <li>Verschickte E-Mails, gespeicherte oder gedruckte Dokumente, eigene Sicherungen und Papierunterlagen bitte selbst vernichten.</li>
  </ul>
  <h3>Ärztliche Bestätigung</h3>
  <ul>
    <li>Im Abschnitt „Dateien“ (in der Übersicht und beim Bearbeiten) hochladen und das Label „Ärztliche Bestätigung“ setzen – dann wird sie automatisch als hochgeladen erkannt.</li>
    <li>Wurde sie nur vorgelegt, genügt beim Bearbeiten das Häkchen „Ärztliche Bestätigung gesehen“.</li>
    <li>Ob es eine gibt (hochgeladen oder gesehen), zeigen die Übersicht, die Spalte „Ärztl. B.“ der Liste (✓ / ✗) und die Kopfzeile einer neuen Sitzung.</li>
  </ul>
  <h3>{term("Informationen für Klient:in")}</h3>
  <ul>
    <li>{term("Ein freier Text für die Klientin / den Klienten (z. B. Absageregeln, Notfallnummern), einzutragen beim Bearbeiten.")}</li>
    <li>In der Übersicht: „Per E-Mail senden“ verschickt ihn als PDF in einer passwortgeschützten ZIP-Datei (AES-256) über den E-Mail-Versand der Praxis, wie eine Rechnung; das Passwort ist das Rechnungs-Passwort. „Als Mail öffnen“ öffnet das Mailprogramm mit der ZIP-Datei im Anhang (keine Kopie in Downloads). Beides steht im E-Mail-Protokoll.</li>
    <li>Zum Öffnen der ZIP-Datei braucht es ein Programm wie 7-Zip; die eingebaute ZIP-Funktion von Windows kennt diese Verschlüsselung nicht.</li>
  </ul>
  <h3>Liste, Filter und Spalten</h3>
  <ul>
    <li>Die erste Spalte ist das Kürzel, ein Klick darauf (oder auf die Lupe am Zeilenende) öffnet die Person.</li>
    <li>Suche nach Name, Kürzel oder E-Mail, Filter für aktiv / abgeschlossen / alle, Krankenkasse (auch „ohne Kasse“) und Honorar. „Filter löschen“ setzt alles zurück.</li>
    <li>Spaltenköpfe sortieren, ein zweiter Klick dreht die Richtung. Auf kleinen Fenstern gibt es stattdessen „Sortieren nach“.</li>
    <li>Spalten: Kürzel, Nachname, Vorname, E-Mail, Kasse, Honorar, Rechnungen / offen (überfällige zählen zu den offenen) und die Zählung der Sitzungen. Die Zählung zeigt Sitz. (Sitzungen), Einh. (Einheiten) und Beh. (Behandlungen); ob eine Sitzung als Sitzung und als Behandlung zählt, bestimmt ihre Art (siehe Sitzungen). „Ärztl. B.“ zeigt mit ✓ / ✗, ob eine ärztliche Bestätigung vorliegt.</li>
    <li>Pro Zeile: öffnen (Lupe), neue Sitzung, neue Rechnung, bearbeiten, abgeschlossen ein/aus.</li>
    <li>Wie viele Zeilen pro Seite erscheinen, steht unter Einstellungen → Oberfläche (gilt für die ganze Praxis).</li>
  </ul>
  <h3>Warteliste, Familien &amp; Paare, Zusatzfelder</h3>
  <ul>
    <li>Warteliste (Reiter über der Liste): priorisierte Liste von Interessent:innen, mit ↑ / ↓ sortierbar; „{term("Als Klient:in aufnehmen")}“ legt direkt eine:n neue:n {term("Klient:in")} an und entfernt den Eintrag.</li>
    <li>Familien &amp; Paare (Reiter über der Liste): verbindet mehrere {term("Klient:innen")} zu einem Paar, einer Familie oder Gruppe; Gruppen lassen sich bei Sitzungen und Terminen zuordnen.</li>
    <li>Zusatzfelder (Einstellungen → Allgemein → Zusatzfelder): beliebig viele eigene ein- oder mehrzeilige Felder (z. B. Notfallkontakt, Zuweiser:in), die im Formular und in der Übersicht erscheinen.</li>
  </ul>
  <h3>Chronologie &amp; Sitzungsnotizen kopieren</h3>
  <ul>
    <li>Der Reiter „Chronologie“ zeigt alle Sitzungen, Rechnungen, Zahlungserinnerungen, Termine, Berichte, Kassenanträge, E-Mails und eigenen Ereignisse (Telefonat, Notiz, E-Mail, Sonstiges) gesammelt im zeitlichen Verlauf, filterbar nach Art und Suchbegriff.</li>
    <li>„Alle Sitzungsnotizen kopieren“ kopiert alle Sitzungsnotizen dieser Person als Klartext in die Zwischenablage.</li>
  </ul>
  <h3>Einstellungen zu den {term("Klient:innen")}</h3>
  <ul>
    <li>Das Zahnrad führt zu Einstellungen → Praxis: Dort steht die Bezeichnung, ob die Personen in der ganzen Anwendung „Klient:innen“ oder „Patient:innen“ heißen.</li>
    <li>Standardhonorar pro Einheit und Vorlage für Rechnungs-Passwörter (Variablen siehe unten) stehen unter Einstellungen → Rechnungen.</li>
  </ul>
</section>

<section class="card help" id="hilfe-kalender">
  <h2>Kalender und Videotermine (optional)</h2>
  <h3>Kalender</h3>
  <ul>
    <li>Einschalten unter Einstellungen → Kalender („Kalender verwenden“, standardmäßig aus).</li>
    <li>Ansichten: Woche, Tag, Monat und Liste. Termine für bestehende {term("Klient:innen")} oder freie Einträge (z. B. Supervision, Pause).</li>
    <li>Serientermine: wöchentliche oder mehrwöchentliche Wiederholungen (Anzahl oder Enddatum); beim Bearbeiten oder Löschen wahlweise nur diesen oder alle folgenden Termine.</li>
    <li>Status je Termin: geplant, stattgefunden, Nicht erschienen (ohne Überschneidungs- oder Dokumentations-Warnung) oder abgesagt.</li>
    <li>Gruppen (Familien, Paare, Gruppen) lassen sich direkt im Termin zuordnen.</li>
    <li>Überschneidungen warnt easyPrax direkt im Formular und im Kalender.</li>
    <li>„Sitzung dokumentieren“ öffnet eine neue Sitzung mit Person, Datum und Dauer vorausgefüllt.</li>
    <li>Einladungen (mit .ics-Anhang), Erinnerungen und Absagen lassen sich pro Termin senden; auf dem Dashboard gibt es „Erinnerungen für morgen senden“.</li>
    <li>Kalender-Export (.ics): standardmäßig neutral ohne Namen („Termin“); interne Notizen werden nie exportiert.</li>
  </ul>
  <h3>Videotermine (meet.easyprax.at)</h3>
  <ul>
    <li>Bei jeder Person: „Videolink erstellen“ erzeugt einen eigenen Link für Sie und einen für die Person (365 Tage gültig), direkt zum Kopieren oder Versenden per E-Mail.</li>
    <li>„Neuen Link erstellen“ macht den bisherigen sofort unbrauchbar.</li>
    <li>Kalender → Videolinks: zeitlich begrenzte Links (7, 30, 90 oder 365 Tage) für Personen ohne eigenen Eintrag.</li>
    <li>Jede Praxis signiert ihre Links lokal mit einem eigenen Schlüssel; beim Erneuern des Schlüssels werden sofort alle alten Links ungültig.</li>
  </ul>
</section>

<section class="card help" id="hilfe-sitzungen">
  <h2>Sitzungen</h2>
  <h3>Eine Sitzung festhalten</h3>
  <ul>
    <li>Neue Sitzung: {term("Klient:in")}, Datum, Dauer und Dienstleistung wählen (die Dienstleistung ist Pflicht), dann die Notizfelder ausfüllen. Oben zeigt eine Übersicht zur Person bisherige Sitzungen, Einheiten / Stunden, Behandlungen, Kontingent und ärztliche Bestätigung. „zählt als Sitzung“ und „zählt als Behandlung für die Krankenkassa“ kommen aus der Dienstleistung und lassen sich für diese Sitzung ändern.</li>
    <li>Jede Sitzung, die als Sitzung zählt, hat eine laufende Nummer (Nr.) bei dieser Person (1 = erste nach Datum) und eine Lfd. Nr. über alle Sitzungen. Sitzungen, die nicht als Sitzung zählen (z. B. Ausfälle), zählen nicht weiter: statt der Nummer steht das Kürzel der Dienstleistung und die Dauer ist ausgegraut.</li>
    <li>Die Sitzungsfelder (Überschrift, Typ Text oder durchsuchbare Mehrfachauswahl mit Einträgen pro Zeile, Reihenfolge und Zeilen bei Textfeldern) legen Sie selbst fest: Einstellungen → Sitzungen → Sitzungsfelder. Gelöscht wird ein Feld nur für die Zukunft; schon geschriebene Texte bleiben erhalten und sind als „Feld gelöscht“ weiter lesbar.</li>
    <li>„öffentlich“ bei einem Feld: Es kommt auch in die Sitzungsprotokolle mit „nur öffentliche Felder“ (Knopf „Sitzungsprotokolle“ bei {term("Klient:innen")}, z. B. zur Weitergabe). Nicht öffentliche Felder stehen nur im PDF mit allen Feldern.</li>
    <li>„Pflichtfeld“: Speichern geht auch ohne. Solange ein Pflichtfeld leer ist, gilt die Sitzung als unvollständig dokumentiert: In der Sitzungsliste hat jedes Pflichtfeld eine Spalte mit ✓ (ausgefüllt) oder ✗ (fehlt), der Filter „unvollständig dokumentiert“ zeigt nur diese Sitzungen, und das Dashboard listet sie bei den To-dos.</li>
    <li>Die Notizfelder sind groß und lassen sich formatieren: F (fett), K (kursiv), U (unterstrichen) sowie Aufzählung (Punkte) und nummerierte Liste in der Leiste über dem Feld (Enter macht den nächsten Punkt, ein leerer Punkt beendet die Liste); das Mikrofon zum Diktieren sitzt ebenfalls dort. Mit dem Knopf ganz rechts (⛶) füllt das Feld das ganze Fenster (nur die weiße Fläche in der Mitte ist beschreibbar, der graue Rand nicht), Esc oder ✕ schließt es wieder. Die Formatierung erscheint auch in den Sitzungsprotokollen (PDF); in Listen und Vorschauen steht nur der Text (Listenpunkte als „- “). Geräte mit einer älteren Version zeigen Listen als Text mit Tags.</li>
    <li>Sitzungsliste: erste Spalte ist die laufende Nummer über alle Sitzungen (Lfd. Nr., die älteste ist 1; sie wird berechnet), die zweite die Nr. bei der Person (Klick öffnet die Sitzung), am Ende der Zeile der Knopf zum Bearbeiten.</li>
    <li>Filter „Jahr“ (Sitzungen und Rechnungen): Voreinstellung ist das laufende Jahr, „alle Jahre“ zeigt alles. Angeboten werden die Jahre, in denen es Einträge gibt, und das laufende Jahr.</li>
    <li>„Speichern &amp; Rechnung erstellen“ ist die Voreinstellung (Enter-Taste), „Speichern“ legt nur die Sitzung an.</li>
    <li>Ist die Sitzung schon mit einer Rechnung verknüpft, führt ein Link zur Rechnung.</li>
    <li>{term("Klient:in")} wählen (Sitzung und Rechnung): Vorname, Nachname oder Kürzel tippen, die Liste filtert mit; Pfeiltasten und Enter wählen aus. Das Kürzel steht neben dem Namen.</li>
    <li>Löschen: Papierkorb in jeder Sitzungsliste oder „Löschen“ in der Sitzung; Notizen und Dateien gehen mit. Ein Rechnungsentwurf bleibt ohne Sitzung, eine abgeschlossene Rechnung bleibt unverändert.</li>
  </ul>
  <h3>Dauer und Einheiten</h3>
  <ul>
    <li>Die Dauer wählen Sie aus einer Liste (Einstellungen → Sitzungen → Sitzungsdauer). Jede Zeile hat Einheiten, Minuten und optional ein eigenes Honorar.</li>
    <li>Einheiten dürfen Dezimalzahlen sein, z. B. 1,5 oder 1,25.</li>
    <li>Das Honorar der Dauer gilt auf neuen Rechnungen, wenn bei der Person kein eigenes Honorar eingetragen ist. Leer = Standardhonorar × Einheiten.</li>
    <li>„Minuten pro Einheit“ ist für ältere Sitzungen, die nur Minuten haben.</li>
    <li>„Spalte in der Sitzungsliste“ legt fest, ob die Liste Einheiten oder Minuten zeigt.</li>
    <li>Gibt es noch keine Dauer, bietet jede Sitzung 1 bis 4 Einheiten.</li>
  </ul>
  <h3>Dienstleistungen</h3>
  <ul>
    <li>Jede Sitzung hat eine Dienstleistung (Einstellungen → Sitzungen → Dienstleistungen); bei neuen Sitzungen ist sie Pflicht.</li>
    <li>Was bei einer Dienstleistung eingestellt ist, sind Vorgaben: „zählt als Sitzung“ und „zählt als Behandlung für die Krankenkassa“ werden in jede neue Sitzung übernommen und lassen sich in der Sitzung für diese eine Sitzung ändern (zwei Häkchen im Sitzungsformular). Wechselt man die Dienstleistung, werden sie neu übernommen, solange man sie nicht selbst geändert hat.</li>
    <li>Alles ab „Diagnose auf Rechnung“ wird in eine neue Rechnung aus einer Sitzung mit dieser Dienstleistung übernommen und lässt sich auf der Rechnung ändern.</li>
    <li>„zählt als Sitzung“: zählt bei der Anzahl an Sitzungen, die {term("die Klient:in")} bereits hier war (Sitz. und Einh. in der Liste). „zählt als Behandlung für die Krankenkassa“: zählt (Beh. in der Liste, bewilligte Kassensitzungen, Antrag auf Kostenrückerstattung, ärztliche Bestätigung) und bestimmt den Therapiebeginn. Ältere Sitzungen ohne eigene Häkchen folgen der Dienstleistung; Sitzungen ohne Dienstleistung zählen beides.</li>
    <li>Kürzel: ein Buchstabe, z. B. P (leer = erster freier Buchstabe der Dienstleistung). Der Datenimport erkennt die Dienstleistung daran. Bezeichnung: der kurze Name in Listen und Auswahlfeldern (leer = wie „Dienstleistung auf Rechnung“).</li>
    <li>„Dienstleistung auf Rechnung“ steht in der Spalte „Dienstleistung“ der Rechnung (mehrere Zeilen möglich). „Diagnose auf Rechnung“: neue Rechnungen haben das Häkchen „Diagnose“ (Auf der Rechnung angeben) gesetzt und zeigen die ICD-10-Diagnose der Person. „Betrag (€)“: optionaler fester Rechnungsbetrag für diese Dienstleistung (leer = Honorar aus {term("Klient:in")}, Dauer oder Praxis).</li>
    <li>„Zusatztext auf Rechnung“: eigener Absatz unter der Psychotherapiemethode; Variablen und <code>&lt;b&gt;</code>, <code>&lt;i&gt;</code>, <code>&lt;u&gt;</code> sind möglich.</li>
    <li>Das Papierkorb-Symbol löscht eine Zeile. Eine Dienstleistung, die schon verwendet wird, lässt sich umbenennen, aber nicht löschen.</li>
  </ul>
  <h3>Diktat</h3>
  <ul>
    <li>Bei jedem Notizfeld gibt es einen Mikrofon-Knopf, sobald ein Sprachmodell geladen ist (Einstellungen → Sitzungen → Diktat).</li>
    <li>Das Modell (rund 500 MB, nur dafür braucht es Internet) kommt von einer festen Quelle, die Prüfsumme wird vor der Verwendung geprüft. Die Sprache ist Deutsch.</li>
    <li>Die Aufnahme wird auf diesem Gerät umgewandelt, nicht gespeichert und danach sofort aus dem Speicher gelöscht. Der Text ist wie getippt bearbeitbar und wird erst mit „Speichern“ gespeichert.</li>
    <li>Ist der Prozessor zu alt (AVX2 fehlt), steht das dort; das Diktat ist freiwillig.</li>
  </ul>
  <h3>Dateien</h3>
  <ul>
    <li>Dateien &amp; Skizzen: im Sitzungsformular und in der Sitzungsansicht lassen sich Dateien anhängen (bis 20 MB je Datei) oder mit „Skizze zeichnen“ direkt eigene Zeichnungen (Stift, Marker, Radierer, optionale neutrale Körper-Silhouette) als PNG verschlüsselt speichern.</li>
    <li>Familie / Paar / Gruppe: sind Gruppen angelegt, lässt sich im Sitzungsformular optional eine Gruppe zuordnen.</li>
    <li>Fotos (JPEG, PNG, WebP) über 500 KB werden beim Hochladen verkleinert: höchstens 2400 Pixel an der langen Seite, als JPEG. Das gilt für alle Dateien von {term("Klient:innen")}, ärztlicher Bestätigung, Sitzung und Ausbildung; PDF, Word und PNG mit Transparenz bleiben unverändert, ebenso Logo und Unterschrift.</li>
  </ul>
  <h3>Zeitbestätigung</h3>
  <ul>
    <li>„Zeitbestätigung erstellen“ (auf der Seite der Sitzung, in den Listen das Uhr-Symbol der Zeile) macht ein PDF mit Briefkopf, Logo und Stempel / Unterschrift aus den Einstellungen: Name, Datum und, wenn ein Beginn eingetragen wird, die Uhrzeit von – bis (aus der Dauer der Sitzung); sonst die Dauer.</li>
    <li>Keine Diagnose und nichts über die Behandlung. Das PDF liegt danach bei den Dateien der Sitzung; zum Ausdrucken oder Weitergeben dort „Speichern unter …“.</li>
  </ul>
  <h3>Liste und Filter</h3>
  <ul>
    <li>Filter: Datum (enthält), Dienstleistung (auch „ohne Dienstleistung“), Notiz (enthält), Name und der Rechnungsstand: ohne Rechnung, Entwurf, ausständig, überfällig, bezahlt.</li>
    <li>Die Spalte „Rechnung“ verlinkt die Rechnung und öffnet per Symbol das PDF.</li>
  </ul>
</section>

<section class="card help" id="hilfe-berichte">
  <h2>Berichte &amp; Kassenanträge</h2>
  <h3>Berichte &amp; Bestätigungen</h3>
  <ul>
    <li>Bei jeder Person unter „Berichte“: vier Arten (Zeitbestätigung, Behandlungsbestätigung, Befund / Bericht, Freier Brief).</li>
    <li>Vorlagen (Einstellungen → Berichte &amp; Anträge) füllen Namen, Daten, Sitzungen, Diagnosen und Geschlechtsformen (<code>{"${g:er|sie}"}</code>) automatisch vor. In Zeitbestätigungen bleiben klinische Platzhalter aus Datenschutzgründen gesperrt.</li>
    <li>Abschluss-Sperre: Ein Entwurf lässt sich frei bearbeiten; nach „Abschließen“ wird das PDF fest gespeichert und der Bericht ist dauerhaft unveränderlich.</li>
  </ul>
  <h3>Kassenanträge &amp; Kontingente</h3>
  <ul>
    <li>Reiter „Anträge &amp; Kontingente“: Erst- und Folgeanträge (ÖGK, SVS, BVAEB, KFA und andere) mit Status (in Vorbereitung, eingereicht, bewilligt, abgelehnt), Bewilligungsdaten und eigenen Blankoformularen (PDF).</li>
    <li>Bewilligte Sitzungskontingente zeigen verbrauchte und verbleibende Sitzungen direkt oben bei der Person an.</li>
    <li>Automatische Erinnerungen erscheinen im Dashboard unter „To-dos“ (Schwellenwerte für bewilligungsfreie Sitzungen, Restkontingent, Ablaufdatum und offene Anträge unter Einstellungen → Berichte &amp; Anträge).</li>
  </ul>
  <h3>Leistungsnachweis</h3>
  <ul>
    <li>Knopf „Leistungsnachweis“ oben bei der Person: listet alle Sitzungen eines Zeitraums ohne Beträge als PDF auf.</li>
    <li>Wahlweise nur Behandlungssitzungen oder alle Sitzungen sowie als Krankenkassen-Variante mit ICD-10-Diagnosen und Übersicht für die Bewilligung.</li>
  </ul>
</section>

<section class="card help" id="hilfe-rechnungen">
  <h2>Rechnungen</h2>
  <h3>Entwurf</h3>
  <ul>
    <li>Eine Rechnung entsteht normalerweise aus einer Sitzung („Speichern &amp; Rechnung erstellen“). „Rechnung ohne Sitzung anlegen“ in der Liste ist die Ausnahme.</li>
    <li>Im Formular wählt man die Sitzung aus einer Liste aller Sitzungen ohne Rechnung (Nr., Datum, Name); {term("die Klient:in")} ergibt sich daraus. Ohne Sitzung („– keine Sitzung –“) wählt man {term("die Klient:in")} direkt.</li>
    <li>Die Rechnung ist eigenständig: Beim Anlegen und beim Wählen einer anderen Sitzung (solange sie ein Entwurf ist) übernimmt sie aus der Dienstleistung der Sitzung „Dienstleistung auf Rechnung“, „Zusatztext auf Rechnung“ und die Häkchen unter „Auf der Rechnung angeben“. Danach zählt nur, was auf der Rechnung steht; spätere Änderungen an der Dienstleistung ändern bestehende Rechnungen nicht.</li>
    <li>Auf der Rechnung angeben: Diagnose (ICD-10-Diagnose der Person), SVNR und Adresse (Straße, PLZ und Ort) lassen sich je Rechnung ein- und ausschalten. Der Name steht immer auf der Rechnung.</li>
    <li>Ob die Rechnung als Psychotherapie (mit Einheiten und Minuten), Erstgespräch oder Ausfallhonorar gedruckt wird, legt die Dienstleistung der Sitzung beim Anlegen fest („Abrechnung als“); ohne Sitzung ist es Psychotherapie.</li>
    <li>Abschnitte im Formular: Sitzung, Leistung (Datum, Einheiten, Betrag), Zahlung (Zahlungsart, Fällig am), Rechnungstext, Auf der Rechnung angeben und Bemerkungen (nur intern). „Zur Sitzung“ in der unteren Leiste (und als Symbol in der Liste) öffnet die verknüpfte Sitzung.</li>
    <li>Betrag leer = Honorar × Einheiten. Fällig am leer = Datum + Zahlungsziel der Praxis.</li>
    <li>Ein Entwurf hat eine vorläufige Nummer; die endgültige wird beim Abschließen vergeben. Die Vorschau zeigt das PDF genau so, wie es verschickt wird.</li>
    <li>Der Entwurf zeigt links neben der Vorschau alle Felder (der Speichern-Knopf bleibt auf einer weißen Leiste am unteren Rand); Änderungen werden von selbst gespeichert, die Vorschau aktualisiert sich. Ein Knopf „Bearbeiten“ ist nicht nötig. Löschen geht über den Knopf links.</li>
    <li>Das Datum einer Rechnung aus einer Sitzung ist das Datum der Sitzung (auch beim Wählen einer anderen Sitzung); ohne Sitzung gilt heute. Es lässt sich ändern.</li>
  </ul>
  <h3>Abschließen und Versenden</h3>
  <ul>
    <li>„Direkt senden“ zeigt zuerst die E-Mail (Empfänger, Betreff, Text, Anhang). Betreff und Text lassen sich dort ändern, nur für diese Mail; die Vorlage bleibt. Erst „Jetzt verschicken“ sendet über den E-Mail-Versand von easyPrax; damit ist die Rechnung abgeschlossen.</li>
    <li>„Als Mail öffnen“ schließt die Rechnung ab und öffnet das eigene Mailprogramm mit Empfänger, Betreff, Text und dem verschlüsselten PDF im Anhang; dort lässt sich die Mail noch ändern und wird von dort gesendet.</li>
    <li>Dabei bleibt keine Kopie des PDFs in Downloads oder einem anderen Ordner liegen: Linux übergibt es aus dem Arbeitsspeicher (gelöscht nach 1 Stunde oder beim Beenden), Windows löscht es gleich nach der Übergabe.</li>
    <li>Unterstützt: Thunderbird, KMail, Evolution (Linux); Outlook, Thunderbird (Windows). Mit einem anderen Mailprogramm erscheint ein Hinweis, die Rechnung bleibt dann ein Entwurf.</li>
    <li>Absender: Thunderbird unter Linux nimmt die Absender-Adresse aus Einstellungen → E-Mail; Outlook, KMail, Evolution und Thunderbird unter Windows nehmen ihr Standardkonto, dort den Absender selbst prüfen.</li>
    <li>Die Rechnung gilt als verschickt; das E-Mail-Protokoll vermerkt „an das Mailprogramm übergeben“.</li>
    <li>Eine schon verschickte Rechnung zeigt weiter „Direkt senden“ und „Als Mail öffnen“. easyPrax fragt vorher nach; jede Sendung steht im E-Mail-Protokoll, „Verschickt“ zeigt die letzte.</li>
    <li>Der Anhang ist ein PDF, verschlüsselt mit dem Rechnungs-Passwort der Person. Das Passwort steht nicht in der E-Mail; geben Sie es der Person auf anderem Weg weiter.</li>
    <li>Ohne E-Mail-Adresse bei der Person geht „Direkt senden“ nicht; „Als Mail öffnen“ (Adresse im Mailprogramm eintragen) und „Ohne E-Mail abschließen“ (zum Drucken) gehen.</li>
    <li>Abschließen vergibt die feste Nummer, speichert das PDF und führt zurück zur Rechnungsübersicht. Nach dem Verschicken lässt sich nur noch „bezahlt“ ändern.</li>
    <li>In der Rechnungsliste bieten die Symbole am Zeilenende: öffnen (Lupe), bearbeiten (Stift, solange änderbar), drucken, zur Sitzung sowie bezahlt / unbezahlt bzw. Entwurf löschen.</li>
    <li>Scheitert der Versand, bleibt die Rechnung abgeschlossen mit dem Vermerk „E-Mail nicht verschickt“; „Erneut senden“ versucht es nochmal. Das Dashboard erinnert daran.</li>
    <li>„Drucken“ und „PDF speichern unter …“ (verschlüsselt mit dem Passwort oder unverschlüsselt) stehen jederzeit zur Verfügung. Eine gespeicherte Datei liegt außerhalb von easyPrax und ist dort nicht mehr geschützt.</li>
  </ul>
  <h3>Abgeschlossene Rechnung bearbeiten</h3>
  <ul>
    <li>„Bearbeiten“ gibt es, solange die Rechnung nicht verschickt ist. Als verschickt gilt sie nach „Direkt senden“ und nach „Als Mail öffnen“; ein gescheiterter Versand zählt nicht.</li>
    <li>Haben Sie die Rechnung anders übergeben, z. B. ausgedruckt, dürfen Sie sie nicht mehr bearbeiten. Nicht übergebene Ausdrucke vorher vernichten.</li>
    <li>Nummer, {term("Klient:in")}, Sitzung und Jahr bleiben; alles andere lässt sich ändern.</li>
    <li>Speichern erstellt ein neues PDF mit den heutigen Stammdaten. Jedes bisherige PDF bleibt mit seiner Zeit unter „Frühere Fassungen“ auf der Rechnung.</li>
    <li>Bearbeiten zwei Geräte gleichzeitig, gilt die spätere Fassung. Hat ein Gerät die Rechnung inzwischen verschickt, gilt die verschickte; die andere Fassung bleibt sichtbar.</li>
  </ul>
  <h3>Zahlungsart und bezahlt</h3>
  <ul>
    <li>Zahlungsart: Überweisung, bar oder Karte. Bar und Karte gelten sofort als bezahlt und haben keine Fälligkeit.</li>
    <li>QR-Code: In den Einstellungen der Rechnungen lässt sich ein QR-Code für die Überweisung einschalten (IBAN, Betrag und Rechnungsnummer). Banking-Apps füllen die Überweisung damit aus; dafür müssen unter Einstellungen → Rechnungen → Bankverbindung Kontoinhaber:in und IBAN eingetragen sein.</li>
    <li>Überweisung: nach Zahlungseingang „Als bezahlt markieren“ mit dem Datum (vorbelegt mit heute); „Als unbezahlt markieren“ bzw. „Zurück auf offen“ nimmt es zurück. Beides geht auch direkt per Symbol in der Liste.</li>
    <li>Überfällig ist eine abgeschlossene, offene Rechnung nach dem Fälligkeitsdatum. Sie bleibt offen: Sie zählt überall bei den offenen Rechnungen mit (Filter, Summen, offene Rechnungen) und zeigt beide Kennzeichen, „offen“ und „überfällig“. Der Filter „überfällig“ zeigt nur diese.</li>
  </ul>
  <h3>Zahlungen importieren</h3>
  <ul>
    <li>Rechnungen → „Zahlungen importieren“ in der unteren Leiste.</li>
    <li>Aus dem Bankexport die Spalte „Verwendungszweck“ kopieren und einfügen (eine Zeile je Buchung), oder eine ganze Tabelle bzw. CSV-Datei; Verwendungszweck, Betrag und Buchungsdatum werden an den Überschriften erkannt und lassen sich ändern.</li>
    <li>Gesucht wird die Rechnungsnummer (7 Ziffern, z. B. 2026017) als eigenständige Zahl im Text. Der QR-Code der Rechnung schreibt „Rechnung &lt;Nr&gt;“ in den Verwendungszweck, so passt jede QR-Überweisung.</li>
    <li>Nur abgeschlossene, offene Überweisungsrechnungen werden zugeordnet. Schon bezahlte, doppelte, nicht gefundene und Zeilen mit mehreren Nummern lassen sich nicht übernehmen.</li>
    <li>Passt der Betrag, ist die Zeile angehakt; weicht er ab, wird sie gewarnt und bleibt unangehakt.</li>
    <li>„Bezahlt am“ ist das Buchungsdatum (ohne Datum heute, nie in der Zukunft) und lässt sich pro Zeile ändern.</li>
    <li>Alle angehakten Zeilen werden zusammen übernommen oder keine. Gespeichert wird nur „bezahlt am“ der Rechnungen; der eingefügte Text bleibt nicht erhalten, nichts verlässt das Gerät.</li>
  </ul>
  <h3>Storno / Gutschrift, USt-Sätze, Zahlungserinnerungen &amp; Briefpapier</h3>
  <ul>
    <li>Storno / Gutschrift: Jede abgeschlossene Rechnung (auch bereits verschickte) lässt sich stornieren; easyPrax erstellt eine abgeschlossene Stornorechnung mit negativer Summe und eigener Nummer, die Originalrechnung bleibt unverändert erhalten.</li>
    <li>USt-Sätze: je Dienstleistung oder direkt auf der Rechnung einstellbar (0 % steuerfrei bis 99 %); Netto, USt und Brutto werden automatisch ausgewiesen und fließen in die USt-Übersicht ein.</li>
    <li>Zahlungserinnerungen (Stufen 1–3): Für offene Rechnungen lassen sich Zahlungserinnerung (Stufe 1), 1. Mahnung (Stufe 2) und 2. Mahnung (Stufe 3) mit Mahngebühr und neuem Fälligkeitsdatum als PDF erstellen, speichern, drucken und per E-Mail versenden.</li>
    <li>Unter Einstellungen → Rechnungen → Zahlungserinnerungen lassen sich Zahlungsfrist, Mahngebühr, PDF-Standardtexte sowie der Anhang für Zahlungserinnerungen (eigenes PDF oder Originalrechnung noch einmal) einstellen; die E-Mail-Vorlagen (Du &amp; Sie je Typ) stehen unter Einstellungen → Rechnungen → E-Mail-Vorlagen.</li>
    <li>Briefpapier: unter Einstellungen → Allgemein → Praxis lässt sich ein eigenes Briefpapier als Hintergrund hinterlegen; oberer/unterer Rand und Ausblenden des eigenen Briefkopfs sind einstellbar.</li>
  </ul>
  <h3>Importierte Rechnungen</h3>
  <ul>
    <li>Rechnungen aus einem Datenimport haben kein gespeichertes PDF und lassen sich weiter bearbeiten; ihre Nummer bleibt. Das PDF wird bei Bedarf mit den heutigen Einstellungen neu erstellt.</li>
  </ul>
  <h3>Liste und Filter</h3>
  <ul>
    <li>Filter: Nummer, Datum, Art, Betrag, Status und Name. Spalten sind sortierbar. Die Filterleiste bleibt einzeilig und wird bei wenig Platz schmaler.</li>
    <li>Die Liste zeigt die Zahlungsart in einer eigenen Spalte; ein Symbol weist auf Bemerkungen hin. „Art“ ist die erste Zeile von „Dienstleistung auf Rechnung“.</li>
    <li>Alle Spalten mit Symbolen heißen „Aktionen“.</li>
    <li>Symbole am Zeilenende: Entwurf löschen (mit Rückfrage; stammt er aus einer Sitzung, fragt easyPrax danach, ob die Sitzung auch gelöscht werden soll), „als bezahlt markieren“ (fragt nach dem Datum), „als unbezahlt markieren“. Die Rechnungen in der Übersicht jeder Person haben dieselben Spalten und Symbole.</li>
    <li>Zahnrad oben rechts = Einstellungen → Rechnungen: Bankverbindung, Schrift, Zahlungstexte, Zahlungsziel, was auf der Rechnung steht (QR-Code, Diagnose), Umsatzsteuer, E-Mail-Vorlagen. Briefkopf und Logo: Einstellungen → Allgemein → Praxis. Siehe Einstellungen unten.</li>
  </ul>
</section>

<section class="card help" id="hilfe-finanzen">
  <h2>Finanzen (optional)</h2>
  <h3>Übersicht &amp; Buchungen</h3>
  <ul>
    <li>Einschalten unter Einstellungen → Finanzen („Finanzen verwenden“, standardmäßig aus).</li>
    <li>Monats- und Jahresübersicht nach Zufluss-Abfluss-Prinzip (Honorare aus bezahlten Rechnungen, Zusatzeinnahmen, Ausgaben und Ergebnis) samt Aufschlüsselung nach USt-Sätzen.</li>
    <li>Buchungen: Ausgaben und Zusatzeinnahmen mit Datum, Bruttobetrag, Kategorie, Zahlungsart, USt-Satz, optionaler Rechnungsnummer (bei Zusatzeinnahmen) und verschlüsseltem Beleg-Upload (bis 20 MB).</li>
    <li>Wiederkehrend: monatliche, vierteljährliche oder jährliche Daueraufträge anlegen und alle fälligen Buchungen auf Knopfdruck erzeugen.</li>
  </ul>
  <h3>Fahrtenbuch &amp; Taggeld</h3>
  <ul>
    <li>Dienstliche Fahrten mit Strecke, Zweck (ohne Namen von {term("Klient:innen")}), Kilometern sowie Abfahrts- und Rückkehrzeit erfassen.</li>
    <li>Kilometergeld wird automatisch nach dem gültigen Satz ab Stichtag berechnet (Warnung bei Überschreiten der österreichischen 30.000-km-Grenze), Taggeld nach der österreichischen Zwölftelregelung (§ 26 Z 4 EStG).</li>
    <li>Fahrtenbuch als druckfertiges PDF pro Kalenderjahr; Kategorien, Kilometergeld-Sätze und Taggeld-Regeln stehen unter Einstellungen → Finanzen.</li>
  </ul>
  <h3>USt-Übersicht, Bankimport &amp; Excel-Export</h3>
  <ul>
    <li>USt-Übersicht: quartalsweise und jährliche Aufstellung von Umsatzsteuer, Vorsteuer und Zahllast, umschaltbar zwischen Ist-Besteuerung (nach Zahlung) und Soll-Besteuerung (nach Rechnungsdatum).</li>
    <li>Bankimport: Kontoauszüge als CSV oder per Copy-Paste einlesen; Spalten, Vorzeichen, mögliche Duplikate und bestehende Rechnungsnummern werden automatisch erkannt.</li>
    <li>Excel-Export (.xlsx): fünf Tabellenblätter (Übersicht, Honorare, Buchungen, Fahrtenbuch, USt) für die Steuerberatung — ohne Namen von {term("Klient:innen")}.</li>
  </ul>
</section>

<section class="card help" id="hilfe-module">
  <h2>Supervisionen und Ausbildungen (optional)</h2>
  <h3>Einschalten</h3>
  <ul>
    <li>Einstellungen → Supervisionen bzw. Ausbildungen: Häkchen „… verwenden“. Dann erscheint der Bereich im Hauptmenü, nach den Rechnungen, und ein Zähler im Dashboard.</li>
    <li>Ausschalten blendet nur aus: alles Erfasste bleibt gespeichert und kommt beim Einschalten wieder. Nur „Daten löschen“ entfernt es.</li>
    <li>Die Einstellungen gelten für alle verbundenen Geräte.</li>
  </ul>
  <h3>Supervisionen</h3>
  <ul>
    <li>Eine Supervision hat Supervisor:in (frühere Namen werden vorgeschlagen), Datum, Stunden (Dezimal mit Komma, z. B. 1,5; Standard 1) und, wenn gewünscht, die Sitzung, um die es ging.</li>
    <li>Die Sitzung darf leer bleiben. Wird sie später gelöscht, bleibt die Supervision mit ihren Stunden erhalten.</li>
    <li>Auf der Seite einer Sitzung stehen ihre Supervisionen, dort fügt „+ Supervision hinzufügen“ eine hinzu.</li>
    <li>Benötigte Stunden (leer = kein Zähler) und Zeitraum: „pro Jahr“ (laufendes Kalenderjahr), „X Jahre“ (mehrere Jahre, optional ab Startdatum), „Eigener Zeitraum“ (frei wählbare Daten von/bis) oder „während der Ausbildung unter Supervision“ (alle erfassten Stunden). Das Dashboard zeigt „x von y Stunden“ mit Fortschrittsbalken.</li>
  </ul>
  <h3>Ausbildungen</h3>
  <ul>
    <li>Eine Ausbildung hat Titel (Pflicht), Datum, ECTS (Dezimal mit Komma), Bemerkungen und Dateien (z. B. Zeugnis; wie bei Sitzungen verschlüsselt und synchronisiert, Fotos werden verkleinert).</li>
    <li>Einstellungen: wie viele ECTS bis wann nötig sind, optional ab welchem Datum gezählt wird.</li>
    <li>Das Dashboard zeigt „x von y ECTS“ bis zum Fälligkeitsdatum, die Anzahl der Ausbildungen und den Balken. Nach dem Datum steht dort klar, ob das Ziel erreicht wurde oder wie viele ECTS fehlen. Es zählen nur Ausbildungen zwischen „ab“ und „bis“.</li>
  </ul>
  <h3>Listen</h3>
  <ul>
    <li>Neueste zuerst, mit Summe (Stunden bzw. ECTS) und Filter nach Jahr und Text. Zeile anklicken oder das Stift-Symbol zum Bearbeiten; Löschen fragt vorher nach.</li>
  </ul>
</section>

<section class="card help" id="hilfe-statistiken">
  <h2>Statistiken (im Dashboard, unter den offenen Rechnungen)</h2>
  <ul>
    <li>Oben: Kreisdiagramm {term("Klient:innen")} laufend und abgeschlossen sowie Kennzahlen (Einheiten und Sitzungen pro {term("Klient:in")}, Abstand der Sitzungen, Dauer abgeschlossener Therapien).</li>
    <li>In der Mitte: Sitzungen pro Tag der letzten 48 Tage (Tage ohne Sitzung = 0).</li>
    <li>Darunter zwei Diagramme: Sitzungen pro Monat und Rechnungsbetrag pro Monat, jeweils mit der Summe.</li>
    <li>Das Jahr lässt sich mit den Pfeilen wählen; es gibt nur Jahre mit Daten (und das laufende). Die Zahlen werden auf diesem Gerät aus Ihren Daten berechnet.</li>
  </ul>
</section>

<section class="card help" id="hilfe-einstellungen">
  <h2>Einstellungen</h2>
  <ul>
    <li>Acht Bereiche oben: Allgemein, Sitzungen, Rechnungen, Kalender, Finanzen, Berichte &amp; Anträge, Supervisionen und Ausbildungen; oben rechts hilft die Suchleiste beim schnellen Auffinden jeder Einstellung.</li>
    <li>Allgemein: Praxis (mit der Bezeichnung {term("Klient:in")} / Patient:in), Zusatzfelder, E-Mail (mit SMTP-Auto-Erkennung), Geräte und Synchronisierung, Sicherheit, Datenimport, Export &amp; Sicherung, Daten löschen, Oberfläche, Über.</li>
    <li>Sitzungen: Sitzungsfelder, Dienstleistungen, Sitzungsdauer, Diktat. Rechnungen: Rechnungen (mit Standardhonorar, Bankverbindung, Briefpapier, Zahlungsziel-Anzeige, Mahnwesen und Passwortvorlage), E-Mail-Vorlagen.</li>
    <li>Kalender, Finanzen, Supervisionen und Ausbildungen: optionale Bereiche, die sich in ihren jeweiligen Einstellungen ein- oder ausschalten lassen.</li>
    <li>Berichte &amp; Anträge: Berichtsvorlagen, Blankoformulare und Antrags-Erinnerungen.</li>
    <li>Das Zahnrad oben rechts in den Listen führt direkt zum passenden Bereich.</li>
    <li>„Zurück“ oben links (oder Alt + ←) führt zur vorigen Seite, wie im Browser.</li>
  </ul>
  <h3>Praxis und Briefkopf</h3>
  <ul>
    <li>Briefkopf: eine Zeile pro Zeile (Name, Titel, Adresse, E-Mail); die erste wird größer gedruckt. Text markieren und F / K / U für fett, kursiv, unterstrichen.</li>
    <li>Status: „Eingetragen“ oder „In Ausbildung unter Supervision“. In Ausbildung steht das statt des Eintragungsvermerks auf allen Dokumenten, neue Rechnungen haben „SVNR“ nicht angehakt, und die Dienstleistung „Psychotherapie in Ausbildung unter Supervision“ (zählt nicht als Behandlung für die Krankenkassa) wird angelegt, falls sie fehlt.</li>
    <li>Alles bis zur Bezeichnung steht in der Gruppe „Basisdaten“, Logo und Stempel in einer eigenen Gruppe.</li>
    <li>Eintragungsvermerk (klein oben rechts) und Psychotherapiemethode. Die Bankverbindung steht bei Einstellungen → Rechnungen.</li>
    <li>Logo und Stempel / Unterschrift: PNG oder JPEG bis 5 MB; sie stehen auf Rechnungen und anderen Dokumenten (z. B. Zeitbestätigung). Die Ausrichtung des Stempels ist wählbar.</li>
  </ul>
  <h3>Rechnungen</h3>
  <ul>
    <li>Bankverbindung: Kontoinhaber:in, IBAN und BIC (für Zahlungstext und QR-Code).</li>
    <li>Schrift des Rechnungs-PDFs. Gilt für neue Rechnungen und Entwürfe; abgeschlossene bleiben, wie sie sind.</li>
    <li>Zahlungstext für Überweisung und für bar, Zusatztext, Zahlungsziel in Tagen (0 = kein Fälligkeitsdatum), Anzeige des Zahlungsziels auf der Rechnung (Datum „Zahlbar bis“, eigener Text oder nichts; das Fälligkeitsdatum dient im Hintergrund immer zur Erkennung von „überfällig“), UID-Nummer und USt-Hinweis, ob die Diagnose standardmäßig gedruckt wird.</li>
    <li>Texte erlauben Variablen und <code>&lt;b&gt;</code>, <code>&lt;i&gt;</code>, <code>&lt;u&gt;</code>.</li>
  </ul>
  <h3>E-Mail und Versand</h3>
  <ul>
    <li>Rechnungen gehen direkt von diesem Gerät über das Postfach der Praxis hinaus (SMTP): Absender-Name und -Adresse, „SMTP erkennen“ füllt Server, Port und Verschlüsselung für bekannte Anbieter automatisch vor.</li>
    <li>Die Zugangsdaten werden verschlüsselt gespeichert und mit den anderen Geräten synchronisiert.</li>
    <li>„Kopie an mich“ schickt jede E-Mail als Blindkopie an die Absender-Adresse.</li>
    <li>„Testmail senden“ prüft die gespeicherten Einstellungen (vorher speichern).</li>
    <li>„Signatur“ (letztes Feld): Text unter jeder Mail aus easyPrax, nach der Trennzeile „-- “; auch bei „Als Mail öffnen“. Leer = keine.</li>
    <li>Das E-Mail-Protokoll listet jede verschickte oder gescheiterte E-Mail. „An den Mailserver übergeben“ heißt nur, dass der Server sie angenommen hat.</li>
  </ul>
  <h3>Vorlagen und Variablen</h3>
  <ul>
    <li>E-Mail-Vorlagen (Einstellungen → Rechnungen → E-Mail-Vorlagen): beliebig viele, eine ist Standard. Jede hat einen Text und einen eigenen Text für Bar- und Kartenzahlung.</li>
    <li>„Du-Form“ bestimmt die automatische Anrede („Liebe Nina“ statt „Sehr geehrte Frau Muster“).</li>
    <li>Variablen werden in <code>{"${…}"}</code> geschrieben: anrede, name, vorname, nachname, rechnungsnummer, datum, betrag, zahlungsmittel, faellig, praxis. Unbekannte Namen werden beim Speichern abgelehnt. Die Liste steht auch in den Einstellungen.</li>
    <li>Rechnungs-Passwörter: Variablen vorname, nachname, initialen, kuerzel, geburtsdatum, geburtsjahr, beginnjahr, zufall, woerter (4 zufällige Wörter, z. B. Tisch-Wolke-Birne-Hafen). Fehlt ein Wert, nimmt easyPrax einen zufälligen.</li>
  </ul>
  <h3>Geräte und Synchronisierung</h3>
  <ul>
    <li>Adresse des Sync-Servers (Standard voreingestellt; leer = Synchronisierung aus) und der einmalige Zugangscode für eine neue Praxis.</li>
    <li>Der Server speichert nur verschlüsselte Daten. Ohne Server arbeitet die Anwendung normal auf diesem Gerät weiter.</li>
    <li>Die Liste der Geräte zeigt Name, Datum des Hinzufügens, „dieses Gerät“ und entfernte Geräte. Dort lässt sich der Gerätename ändern.</li>
    <li>Bitte immer alle Geräte aktualisieren: Arbeitet ein Gerät mit einer neueren Version, werden ältere erst nach ihrem Update wieder synchronisiert. Ihre Änderungen bleiben erhalten.</li>
    <li>Welche Geräte noch fehlen, steht im Dashboard und in der Liste der Geräte.</li>
  </ul>
  <h3>Sicherheit</h3>
  <ul>
    <li>Verschlüsselung dieses Geräts: easyPrax prüft Festplatte, Auslagerung (Swap) und Ruhezustand.</li>
    <li>Automatisch sperren nach einer wählbaren Zahl Minuten ohne Eingabe.</li>
    <li>Passwort ändern: gilt nur für dieses Gerät; der Wiederherstellungsschlüssel bleibt derselbe.</li>
  </ul>
  <h3>Datenimport</h3>
  <ul>
    <li>{term("Klient:innen")}, Sitzungen und alte Rechnungen aus einer CSV-Datei oder aus Excel eingefügt. Reihenfolge: zuerst die {term("Klient:innen")}.</li>
    <li>Die erste Zeile enthält Spaltenüberschriften; sie werden automatisch zugeordnet und lassen sich ändern. Die Vorschau speichert nichts, erst „importieren“ übernimmt.</li>
    <li>Ganze SVNR (z. B. 1234 050390): Übernommen werden die ersten 4 Stellen; fehlt das Geburtsdatum, kommt es aus den letzten 6. Passen sie nicht zum Geburtsdatum, bleibt die Nummer unverändert.</li>
    <li>Zuordnung von Sitzungen und Rechnungen zu {term("Klient:innen")} über Kürzel, Name oder E-Mail.</li>
    <li>Zeilen mit fehlendem Pflichtwert und Duplikate werden übersprungen. Mit „Bestehende Daten überschreiben“ ersetzen gefüllte Zellen das Gespeicherte; leere ändern nichts. Abgeschlossene Rechnungen aus easyPrax überschreibt der Import nie.</li>
    <li>Beim Überschreiben ist nur die Spalte Pflicht, die den Eintrag erkennt: {term("Klient:innen")} am Kürzel (ohne Kürzel-Spalte am Namen), Rechnungen an der Rechnungsnummer, Sitzungen an {term("Klient:in")} und „Nr.“ (laufende Nummer der Sitzung bei dieser Person, 1 = erste nach Datum, wie vor dem Import; ohne Nr. am Tag). So lassen sich einzelne Spalten nachträglich ergänzen. Findet eine Zeile nichts, wird sie neu angelegt, wenn die üblichen Pflichtwerte da sind, sonst übersprungen.</li>
    <li>Vorschau: alle Zeilen, nur Zeilen mit Problemen oder nur überschriebene; bei vielen Zeilen zeigt „Alle anzeigen“ den Rest.</li>
    <li>Alte Rechnungen kommen mit ihrer Nummer als abgeschlossen und versendet; ohne „Bezahlt am“ gelten Überweisungen als offen.</li>
    <li>Word-Import: ein Ordner mit .docx-Dateien; jede wird zum Text einer Sitzung. Der Dateiname (Muster mit Kürzel und Datum) sagt, zu wem und wann; der Text kommt in das gewählte Sitzungsfeld. Gibt es am Tag schon eine Sitzung mit leerem Feld, kommt er dort hinein. Die Dateien bleiben unverändert; ältere .doc-Dateien zuerst als .docx speichern.</li>
  </ul>
  <h3>Daten löschen</h3>
  <ul>
    <li>Löscht alle {term("Klient:innen")}, Sitzungen, Termine, Videolinks, Rechnungsentwürfe, Supervisionen, Ausbildungen und das E-Mail-Protokoll in einem Schritt, z. B. nach einem misslungenen Import.</li>
    <li>Abgeschlossene Rechnungen bleiben (7 Jahre Aufbewahrungspflicht, § 132 BAO), mit ihnen die zugehörigen {term("Klient:innen")}.</li>
    <li>Wahlweise auch die Einstellungen zurück auf den Stand einer neuen Praxis; der Name der Praxis bleibt. Geräte, Passwort und Synchronisierung bleiben immer.</li>
    <li>Gilt für alle verbundenen Geräte und lässt sich nicht rückgängig machen. Zur Sicherheit zweimal bestätigen und „ALLES LÖSCHEN“ eintippen.</li>
  </ul>
  <h3>Über und Updates</h3>
  <ul>
    <li>Zeigt die Version und sucht nach Updates. Ein Update wird nach Bestätigung installiert; vorher wird die Anwendung gesperrt, danach startet sie neu.</li>
    <li>Außerdem prüft easyPrax beim Start, bei jedem Entsperren und täglich, ob eine neue Version da ist, und zeigt oben einen Hinweis mit Link zu den Versionshinweisen.</li>
    <li>Der Link „www.easyprax.at“ öffnet die Website im Browser.</li>
  </ul>
</section>

<section class="card help" id="hilfe-export">
  <h2>Export und Sicherung</h2>
  <ul>
    <li>Automatische Cloud-Sicherungen (mit Sync): beim ersten Start jedes Tages erstellt easyPrax automatisch eine Ende-zu-Ende-verschlüsselte Sicherungsdatei (.easyprax) und speichert sie verschlüsselt in der Sync-Cloud (Aufbewahrung: 7 täglich, 4 wöchentlich, 12 monatlich).</li>
    <li>Verschlüsselte Sicherung (.easyprax, Einstellungen → Export & Sicherung): enthält die gesamte Praxis samt Dateien; nur das gedruckte Wiederherstellungsblatt kann sie öffnen.</li>
    <li>Das Dashboard erinnert regelmäßig an eine neue Sicherung (Standard: wöchentlich / 7 Tage; Abstand oder „Aus“ einstellbar unter Einstellungen → Export &amp; Sicherung); funktioniert auch ohne Sync-Server.</li>
    <li>Beim Einrichten eines neuen Geräts stellt „Aus Sicherungsdatei wiederherstellen“ alles vollständig offline wieder her.</li>
    <li>Datenexport (ZIP, DSGVO Art. 15 / 20): gesamte Praxis oder einzelne Person („Daten exportieren“) mit Word-Übersicht, JSON, CSV, Rechnungs-PDFs und Dateien; fragt vorher erneut nach dem Passwort.</li>
  </ul>
</section>

<section class="card help" id="hilfe-oberflaeche">
  <h2>Oberfläche (Farben, Darkmode, Hilfetexte)</h2>
  <ul>
    <li>Einstellungen → Oberfläche: Eine Farbe wählen (Farbfeld oder Vorschlag); alle anderen Farben der Anwendung werden daraus abgeleitet.</li>
    <li>Darkmode: dunkle Flächen mit hellem Text.</li>
    <li>Hilfetexte anzeigen: schaltet die blauen Hinweiskästen mit dem „?“ und die kleinen Hinweise unter den Feldern aus oder ein.</li>
    <li>Rechtschreibprüfung (Deutsch): prüft Tippfehler offline mit eingebautem österreichischem Wörterbuch (inkl. Psychotherapie-Fachbegriffen) direkt auf diesem Gerät (Standard: ein).</li>
    <li>Automatische Korrektur (Deutsch): ersetzt eindeutige Tippfehler und doppelte Großbuchstaben beim Tippen automatisch (z. B. „udn“ → „und“, „THerapie“ → „Therapie“); die Rücktaste macht die letzte Korrektur sofort rückgängig.</li>
    <li>Farbe, Darkmode, Hilfetexte, Rechtschreibprüfung und Autokorrektur gelten nur für dieses Gerät und werden nicht synchronisiert.</li>
    <li>Zeilen pro Seite ({term("Klient:innen")}, Sitzungen, Rechnungen): ab so vielen Zeilen teilt sich die Liste auf Seiten auf, 0 = alle auf einer Seite. Das gilt für die ganze Praxis.</li>
    <li>Auf jeder Einstellungsseite sind die Teile in Gruppen mit Titel gegliedert; die Knöpfe unten speichern die ganze Seite.</li>
  </ul>
</section>

<section class="card help" id="hilfe-sicherheit">
  <h2>Sicherheit und Datenschutz</h2>
  <h3>Ende-zu-Ende-Verschlüsselung</h3>
  <ul>
    <li>Alle Daten der Praxis ({term("Klient:innen")}, Sitzungen, Rechnungen, Dateien, Einstellungen) sind auf jedem Gerät verschlüsselt gespeichert.</li>
    <li>Der Schlüssel der Praxis liegt nur auf Ihren Geräten (jeweils mit dem Gerätepasswort geschützt) und auf dem gedruckten Wiederherstellungsblatt.</li>
    <li>Sitzungsnotizen, Diktat und Rechnungs-PDFs entstehen auf dem Gerät; es gibt keinen Cloud-Dienst, der sie sieht.</li>
  </ul>
  <h3>Was der Server sieht</h3>
  <ul>
    <li>Der Sync-Server hält nur verschlüsselte Daten. Namen, Rechnungen und Notizen kann er nicht lesen.</li>
    <li>Technisch bleibt sichtbar, dass es eine Praxis mit Geräten gibt und wann und wie viel synchronisiert wird (Größe und Zeitpunkt).</li>
    <li>Fällt der Server aus, arbeiten Sie am Gerät normal weiter; ausstehende Änderungen werden später übertragen.</li>
  </ul>
  <h3>Festplattenverschlüsselung</h3>
  <ul>
    <li>easyPrax kann den Computer nicht schützen, wenn er gestohlen wird und die Festplatte offen ist. Deshalb prüft es auf diesem Gerät Festplatten-, Swap- und Ruhezustand-Verschlüsselung (z. B. BitLocker unter Windows, LUKS unter Linux).</li>
    <li>Warnungen stehen auf dem Dashboard und unter Einstellungen → Sicherheit. Lässt sich die Verschlüsselung nicht prüfen, sollten Sie das selbst sicherstellen.</li>
  </ul>
  <h3>Geräte koppeln, entfernen und Schlüssel erneuern</h3>
  <ul>
    <li>Am bestehenden Gerät: Einstellungen → Geräte und Synchronisierung → „Gerät hinzufügen“. Es erscheint ein Kopplungscode (8 Gruppen) und ein QR-Code. Der Code ist nur kurz gültig.</li>
    <li>Am neuen Gerät: „Gerät zu bestehender Praxis hinzufügen“, Code eintippen, Gerätename und Passwort wählen.</li>
    <li>Beide Geräte zeigen eine Prüfzahl. Nur bestätigen („Stimmt überein“), wenn sie gleich ist; sonst hat sich jemand dazwischengeschaltet.</li>
    <li>Danach holt sich das neue Gerät die Daten. Der Praxisschlüssel wird dabei verschlüsselt übertragen.</li>
    <li>Gerät entfernen (Einstellungen → Geräte und Synchronisierung): sperrt das Gerät sofort am Sync-Server und erneuert den Praxisschlüssel für alle übrigen Geräte (braucht den Wiederherstellungsschlüssel). Bereits auf dem entfernten Gerät gespeicherte Daten bleiben dort; alle neuen Daten sind geschützt.</li>
    <li>„Praxisschlüssel erneuern“ wechselt den Schlüssel auch ohne Entfernen eines Geräts; die Geräte prüfen außerdem, ob der Sync-Server Änderungen eines anderen Geräts zurückhält.</li>
    <li>„Sync-Server bereinigen“ (Einstellungen → Geräte und Synchronisierung): ersetzt ältere verschlüsselte Änderungspakete am Server durch einen aktuellen verschlüsselten Stand und löscht ungenutzte Dateien endgültig (Art. 17 DSGVO); läuft nach „Daten vernichten“ automatisch mit.</li>
  </ul>
  <h3>Wiederherstellung</h3>
  <ul>
    <li>Passwort vergessen oder alle Geräte verloren: „Mit Wiederherstellungsschlüssel einrichten“, Schlüssel vom Blatt eintippen, neues Passwort für dieses Gerät wählen.</li>
    <li>Eine Prüfziffer erkennt Tippfehler; Gruppen lassen sich auch einfügen.</li>
    <li>Ohne Wiederherstellungsblatt und ohne ein entsperrbares Gerät sind die Daten nicht zu retten, auch nicht durch den Hersteller. Das ist gewollt.</li>
  </ul>
  <h3>Weitere Schutzmaßnahmen</h3>
  <ul>
    <li>Neue Praxen brauchen einen einmaligen Zugangscode; falsche Codes sperrt der Server nach wenigen Versuchen.</li>
    <li>Rechnungs-PDFs im E-Mail-Anhang sind passwortgeschützt.</li>
    <li>Sperren und automatisches Sperren löschen die Schlüssel aus dem Arbeitsspeicher.</li>
  </ul>
</section>

<section class="card help" id="hilfe-faq">
  <h2>Häufige Fragen</h2>
  <h3>Ich habe das Passwort vergessen.</h3>
  <ul><li>Mit dem Wiederherstellungsblatt neu einrichten (siehe Wiederherstellung). Das Passwort gilt nur pro Gerät; ein anderes Gerät lässt sich weiter entsperren.</li></ul>
  <h3>Das Wiederherstellungsblatt ist weg.</h3>
  <ul><li>Solange ein Gerät entsperrbar ist, laufen die Daten weiter. Das Blatt lässt sich aber nicht neu ausdrucken: Der Schlüssel wird nur bei der Einrichtung angezeigt.</li></ul>
  <h3>Eine Rechnung ist falsch, aber schon abgeschlossen.</h3>
  <ul><li>Noch nicht verschickt: auf der Rechnung „Bearbeiten“ wählen (siehe „Abgeschlossene Rechnung bearbeiten“).</li>
    <li>Schon verschickt: auf der Rechnung „Stornieren (Gutschrift)“ wählen — easyPrax erstellt eine abgeschlossene Stornorechnung mit negativer Summe, danach lässt sich eine korrigierte Rechnung anlegen.</li></ul>
  <h3>Die E-Mail wurde nicht verschickt.</h3>
  <ul>
    <li>Die Rechnung steht auf dem Dashboard unter „Noch nicht verschickt“. Mailserver und Zugangsdaten unter Einstellungen → E-Mail prüfen, „Testmail senden“, dann „Erneut senden“.</li>
    <li>Das E-Mail-Protokoll nennt den Fehler.</li>
  </ul>
  <h3>Die Daten erscheinen nicht auf dem zweiten Gerät.</h3>
  <ul>
    <li>Einstellungen → Geräte und Synchronisierung: Stand und Fehler ansehen. Ausstehende Änderungen werden übertragen, sobald der Server erreichbar ist.</li>
    <li>Ist eine Version veraltet, zuerst aktualisieren.</li>
  </ul>
  <h3>Wie hole ich Daten aus Excel?</h3>
  <ul><li>Unter Einstellungen → Datenimport, in der Reihenfolge {term("Klient:innen")}, Sitzungen, Rechnungen.</li></ul>
  <h3>Wo sehe ich, was ein Update bringt?</h3>
  <ul><li>Einstellungen → Über: „Nach Updates suchen“, dann „Was ist neu?“.</li></ul>
  <p class="muted">Weiter zu <a href={href("/einstellungen/praxis")}>Einstellungen</a>.</p>
</section>

<section class="card help" id="hilfe-nutzungsbedingungen">
  <h2>Nutzungsbedingungen</h2>
  <ul>
    <li>Auf diesem Gerät zugestimmt am {formatDateTime(acceptedAt())}.</li>
    <li>Neue Fassungen zeigt easyPrax beim Start zur Zustimmung an.</li>
  </ul>
  <TermsText />
</section>

<style>
  .toc ol { margin: 0; padding-left: 1.4em; }
  .toc li { padding: 2px 0; }
  .help { max-width: 900px; }
  .help h3 { margin: 16px 0 4px; font-size: 1rem; }
  .help ul { margin: 4px 0 8px; padding-left: 1.3em; }
  .help li { margin: 3px 0; }
</style>
