// Browser mock of the dictation commands (the real ones: src-tauri/src/lib.rs → crate easyprax-speech).
// No microphone, no model: a fake download that moves on with each status poll, a fake recording and a fixed text.

import type { DictationModels, DictationState } from "./dictation";

const MODELS = [
  { id: "small", label: "Standard (small)", description: "Gute Erkennung, auch auf älteren Laptops in vertretbarer Zeit.", size: 487_601_967 },
  { id: "medium", label: "Genauer (medium)", description: "Weniger Fehler bei Fachbegriffen, braucht aber etwa dreimal so lange.", size: 539_212_467 },
];

/** Tests and the dev URL (?diktat=1) set these directly. `fail`: start fails with that code. */
export const mockDictation: { installed: Set<string>; selected: string | null; text: string; fail: string; noisy: boolean } = {
  installed: new Set(), selected: null, text: "Die Klientin berichtet, dass sie seit zwei Wochen besser schläft.", fail: "", noisy: true,
};

let download: { model: string | null; running: boolean; downloaded: number; error: string } = { model: null, running: false, downloaded: 0, error: "" };
let phase: "idle" | "recording" | "transcribing" | "done" = "idle";
let startedAt = 0;
let transcribePolls = 0;

export function mockDictationReset(): void {
  mockDictation.installed = new Set(); mockDictation.selected = null; mockDictation.fail = "";
  download = { model: null, running: false, downloaded: 0, error: "" };
  phase = "idle"; transcribePolls = 0;
}

function err(code: string, message: string): never {
  throw { code, message };
}

function active(): string | null {
  if (mockDictation.selected && mockDictation.installed.has(mockDictation.selected)) return mockDictation.selected;
  return MODELS.find((m) => mockDictation.installed.has(m.id))?.id ?? null;
}

function models(): DictationModels {
  // each poll moves a running download on by a quarter
  if (download.running && download.model) {
    const size = MODELS.find((m) => m.id === download.model)!.size;
    download.downloaded = Math.min(size, download.downloaded + size / 4);
    if (download.downloaded >= size) { download.running = false; mockDictation.installed.add(download.model); }
  }
  const a = active();
  return {
    models: MODELS.map((m) => ({ ...m, installed: mockDictation.installed.has(m.id), active: a === m.id })),
    active: a,
    download: { ...download, total: download.model ? MODELS.find((m) => m.id === download.model)!.size : null },
    cpu_supported: true,
  };
}

function find(id: unknown): string {
  return MODELS.find((m) => m.id === id)?.id ?? err("invalid", `Unbekanntes Modell „${String(id)}“.`);
}

function state(): DictationState {
  switch (phase) {
    case "recording":
      return { phase: "recording", elapsed_ms: Date.now() - startedAt, level: mockDictation.noisy ? 0.3 : 0, full: false, max_seconds: 900, error: "" };
    case "transcribing":
      transcribePolls++;
      if (transcribePolls < 3) return { phase: "transcribing", elapsed_ms: transcribePolls * 500, audio_seconds: 5, progress: transcribePolls * 40 };
      phase = "idle";
      return { phase: "done", text: mockDictation.text };
    default:
      return { phase: "idle" };
  }
}

export function dictationCall(cmd: string, a: Record<string, unknown>): unknown {
  switch (cmd) {
    case "dictation_models": return models();
    case "dictation_download": {
      const id = find(a.model);
      if (download.running) err("busy", "Es läuft schon ein Download.");
      if (!mockDictation.installed.has(id)) download = { model: id, running: true, downloaded: 0, error: "" };
      return models();
    }
    case "dictation_download_cancel":
      download = { model: null, running: false, downloaded: 0, error: "" };
      return models();
    case "dictation_delete": {
      const id = find(a.model);
      if (phase === "recording" || phase === "transcribing") err("busy", "Während eines Diktats lässt sich das Modell nicht entfernen.");
      mockDictation.installed.delete(id);
      return models();
    }
    case "dictation_select": {
      const id = find(a.model);
      if (!mockDictation.installed.has(id)) err("no_model", "Dieses Modell ist nicht heruntergeladen.");
      mockDictation.selected = id;
      return models();
    }
    case "dictation_start":
      if (!active()) err("no_model", "Für das Diktat fehlt das Sprachmodell (Einstellungen → Sitzungen → Diktat).");
      if (mockDictation.fail === "no_microphone") err("no_microphone", "Kein Mikrofon gefunden oder es lässt sich nicht öffnen (Demo). Ist eines angeschlossen und in den Systemeinstellungen freigegeben?");
      if (phase === "recording" || phase === "transcribing") err("busy", "Es läuft schon ein Diktat.");
      phase = "recording"; startedAt = Date.now();
      return state();
    case "dictation_stop":
      if (phase !== "recording") err("not_recording", "Es läuft keine Aufnahme.");
      if (!mockDictation.noisy) { phase = "idle"; return { phase: "error", code: "silent", error: "Es kam kein Ton an. Ist das Mikrofon stummgeschaltet oder in den Systemeinstellungen gesperrt?" }; }
      phase = "transcribing"; transcribePolls = 0;
      return { phase: "transcribing", elapsed_ms: 0, audio_seconds: (Date.now() - startedAt) / 1000, progress: 0 };
    case "dictation_cancel":
      phase = "idle";
      return state();
    case "dictation_state": return state();
  }
  return err("invalid", `Unbekannter Befehl: ${cmd}`);
}

// Dev shortcut in the browser: http://localhost:1420/?mock=unlocked&diktat=1 starts with the small model installed.
if (typeof location !== "undefined" && new URLSearchParams(location.search).get("diktat")) mockDictation.installed.add("small");
