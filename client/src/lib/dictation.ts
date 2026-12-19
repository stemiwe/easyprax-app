// Dictation (speech to text) for session notes. Everything runs in the Tauri shell + crate easyprax-speech:
// microphone, whisper.cpp, the model download. The UI only sends `dictation_*` commands. Optional feature: the
// microphone buttons appear only once a model is installed (Einstellungen → Sitzungen → Diktat).

export interface DictationModel {
  id: string;                    // "small" | "medium"
  label: string;
  description: string;
  size: number;                  // bytes
  installed: boolean;
  active: boolean;               // the one dictation uses
}
export interface DictationModels {
  models: DictationModel[];
  active: string | null;         // null = no model installed: no microphone buttons
  download: { model: string | null; running: boolean; downloaded: number; total: number | null; error: string };
  cpu_supported: boolean;
}
export type DictationState =
  | { phase: "idle" }
  | { phase: "recording"; elapsed_ms: number; level: number; full: boolean; max_seconds: number; error: string }
  | { phase: "transcribing"; elapsed_ms: number; audio_seconds: number; progress: number }
  | { phase: "done"; text: string }                 // handed out once, then "idle"
  | { phase: "error"; code: string; error: string }; // handed out once, then "idle"

/**
 * Puts dictated text into a textarea value at the selection (replacing a selected range), with a space on either
 * side where the neighbouring characters need one. Returns the new value and the caret position after the insert.
 */
export function insertText(value: string, text: string, start: number | null, end: number | null): { value: string; caret: number } {
  const t = text.trim();
  if (!t) return { value, caret: end ?? value.length };
  const s = start === null || start < 0 || start > value.length ? value.length : start;
  const e = end === null || end < s || end > value.length ? s : end;
  const before = value.slice(0, s), after = value.slice(e);
  const lead = before && !/\s$/.test(before) ? " " : "";
  const trail = after && !/^[\s.,;:!?)]/.test(after) ? " " : "";
  const inserted = lead + t + trail;
  return { value: before + inserted + after, caret: s + lead.length + t.length };
}

export function formatDuration(ms: number): string {
  const sec = Math.floor(ms / 1000);
  return `${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`;
}

export function formatSize(bytes: number): string {
  return bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1).replace(".", ",")} GB` : `${Math.round(bytes / 1e6)} MB`;
}
