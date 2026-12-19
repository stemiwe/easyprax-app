// Deleting an invoice draft (Stefan 2026-12-14): afterwards offer to delete its session too.
import type { Invoice } from "./api";
import { ask } from "./confirm.svelte";
import { remove, toast } from "./state.svelte";

/** Deletes the draft, then (if it came from a session) asks whether the session goes as well.
 *  Answers true when the session was deleted. */
export async function deleteDraft(i: Pick<Invoice, "id" | "session_id">): Promise<boolean> {
  await remove("invoice", i.id);
  toast("Der Entwurf wurde gelöscht.");
  if (!i.session_id) return false;
  if (!(await ask("Die zugehörige Sitzung auch löschen, mit ihren Notizen und Dateien?", "Sitzung löschen", true))) return false;
  await remove("session", i.session_id);
  toast("Die Sitzung wurde gelöscht.");
  return true;
}
