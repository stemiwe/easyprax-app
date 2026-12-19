// "Klient:in" or "Patient:in": UI texts are written with "Klient…"; a practice that says "Patient:in" gets them
// reworded (Klient:in, Klient:innen, der Klientin / dem Klienten all follow the same pattern), as in the Django app.

export type Terminology = "K" | "P";

export function term(text: string, terminology: Terminology | null | undefined): string {
  return terminology === "P" ? text.replace(/Klient/g, "Patient").replace(/klient/g, "patient") : text;
}
