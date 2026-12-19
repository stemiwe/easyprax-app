// Dictation state shared by the session form and Einstellungen → Sitzungen → Diktat (types and helpers: dictation.ts).

import { call } from "./api";

/** Shared: whether dictation is usable on this device, and which field records right now (one at a time). */
export const dictation = $state<{ ready: boolean; field: string | null }>({ ready: false, field: null });

let checked = false;

/** Asks the shell once per app run (and again after changes in Einstellungen); any failure = no dictation. */
export async function refreshDictation(force = false): Promise<void> {
  if (checked && !force) return;
  checked = true;
  try {
    const m = await call("dictation_models", {});
    dictation.ready = !!m.active && m.cpu_supported;
  } catch {
    dictation.ready = false;
  }
}
