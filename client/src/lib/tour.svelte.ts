// The guided tour for a new practice: where it stands, per device (localStorage like the look, lib/theme.ts), and
// its steps. It starts once after a new practice was set up on this device; practices that update, and devices
// that join or recover, never see it by themselves. Nothing is created or saved by the tour.
import { term } from "./state.svelte";

const KEY = "easyprax.tour";
/** "todo" = start at the next unlocked screen, "done" = finished or skipped, "off" = never start by itself (test scripts). */
type Status = "todo" | "done" | "off";

function read(): Status | null {
  try {
    const v = localStorage.getItem(KEY);
    return v === "todo" || v === "done" || v === "off" ? v : null;
  } catch { return null; }
}
function write(v: Status): void {
  try { localStorage.setItem(KEY, v); } catch { /* storage unavailable: the tour then just runs when asked */ }
}

export const tour = $state({ active: false, step: 0 });

/** Called when a NEW practice was set up on this device: the tour starts with the first screen. */
export function armTour(): void {
  if (read() !== "off") write("todo");
}

/** Starts the tour when it is due (Main.svelte, once the practice is loaded). */
export function startIfDue(): void {
  if (read() === "todo" && !tour.active) { tour.step = 0; tour.active = true; }
}

/** Starts it on purpose (Hilfe). */
export function restartTour(): void {
  tour.step = 0;
  tour.active = true;
}

export function endTour(): void {
  tour.active = false;
  if (read() !== "off") write("done");
}

export interface TourStep {
  title: string;
  /** Page shown behind the box. */
  page: string;
  /** Selectors of the thing to highlight; the first one that is visible wins (the phone menu hides the tabs). */
  target: string[];
  points: string[];
}

export function tourSteps(): TourStep[] {
  const menu = ".navbtn";
  return [
    { title: "Praxis einrichten", page: "/einstellungen/praxis", target: [".maintabs a[data-route=einstellungen]", menu],
      points: ["Unter „Einstellungen“ stehen die Praxisdaten, das Honorar und die Texte für Rechnungen und E-Mails.", "Tragen Sie zuerst Name, Adresse und Honorar Ihrer Praxis ein.", "Alles andere können Sie später ergänzen."] },
    { title: `Die erste ${term("Klient:in")} anlegen`, page: "/klienten", target: [".maintabs a[data-route=klienten]", menu],
      points: [`Unter „${term("Klient:innen")}“ legen Sie mit „Neu“ eine:n ${term("Klient:in")} an.`, "Pflicht sind nur Vor- und Nachname."] },
    { title: "Die erste Sitzung eintragen", page: "/sitzungen", target: [".maintabs a[data-route=sitzungen]", menu],
      points: ["Unter „Sitzungen“ tragen Sie mit „Neu“ Datum, Dauer und Notizen ein.", `Wählen Sie dazu ${term("die Klientin / den Klienten")} aus.`] },
    { title: "Die erste Rechnung schreiben", page: "/rechnungen", target: [".maintabs a[data-route=rechnungen]", menu],
      points: ["Unter „Rechnungen“ entsteht aus Sitzungen ein Entwurf.", "Prüfen Sie ihn, schließen Sie ihn ab und verschicken Sie ihn per E-Mail."] },
    { title: "Hier finden Sie Hilfe", page: "/hilfe", target: [".maintabs a[data-route=hilfe]", menu],
      points: ["„Hilfe“ erklärt die ganze Anwendung; die Taste F1 öffnet sie überall.", "Die Menüpunkte erreichen Sie auch mit Alt und dem unterstrichenen Buchstaben.", "Die Tour starten Sie in der Hilfe jederzeit neu."] },
  ];
}
