import { beforeEach, describe, expect, it } from "vitest";
import { call } from "./api";
import type { ApiError } from "./api";
import { formatDuration, formatSize, insertText } from "./dictation";
import { MOCK_PASSPHRASE, mockConfig, mockReset } from "./mock";
import { mockDictation, mockDictationReset } from "./mock-dictation";

async function failure(p: Promise<unknown>): Promise<ApiError> {
  try {
    await p;
  } catch (e) {
    return e as ApiError;
  }
  throw new Error("call did not fail");
}

beforeEach(() => {
  Object.assign(mockConfig, { delay: 0, unlockDelay: 0 });
  mockReset({ stage: "unlocked" });
  mockDictationReset();
});

describe("insertText", () => {
  it("inserts at the cursor with spaces where needed", () => {
    expect(insertText("", " Hallo. ", null, null)).toEqual({ value: "Hallo.", caret: 6 });
    expect(insertText("Erster Satz.", "Zweiter Satz.", 12, 12)).toEqual({ value: "Erster Satz. Zweiter Satz.", caret: 26 });
    expect(insertText("Sie wirkt heute.", "sehr ruhig", 9, 9)).toEqual({ value: "Sie wirkt sehr ruhig heute.", caret: 20 });
    expect(insertText("Sie wirkt.", "ruhig", 9, 9).value).toBe("Sie wirkt ruhig.");
    expect(insertText("Zeile 1\n", "Zeile 2", 8, 8).value).toBe("Zeile 1\nZeile 2");
  });

  it("replaces a selection and falls back to appending", () => {
    expect(insertText("Sie ist XXX gekommen.", "pünktlich", 8, 11).value).toBe("Sie ist pünktlich gekommen.");
    expect(insertText("Text", "mehr", 99, 99).value).toBe("Text mehr");
    expect(insertText("Text", "   ", 2, 2)).toEqual({ value: "Text", caret: 2 });
  });

  it("formats", () => {
    expect(formatDuration(0)).toBe("0:00");
    expect(formatDuration(75_400)).toBe("1:15");
    expect(formatSize(487_601_967)).toBe("488 MB");
    expect(formatSize(1_533_763_059)).toBe("1,5 GB");
  });
});

describe("dictation mock", () => {
  it("has no model until one is downloaded in Einstellungen", async () => {
    let m = await call("dictation_models", {});
    expect(m.active).toBeNull();
    expect((await failure(call("dictation_start", {}))).code).toBe("no_model");

    m = await call("dictation_download", { model: "small" });
    expect(m.download.running).toBe(true);
    while (m.download.running) m = await call("dictation_models", {});
    expect(m.active).toBe("small");
    expect(m.models.find((x) => x.id === "small")?.installed).toBe(true);

    m = await call("dictation_delete", { model: "small" });
    expect(m.active).toBeNull();
  });

  it("records, transcribes and hands the text out once", async () => {
    mockDictation.installed.add("small");
    expect((await call("dictation_start", {})).phase).toBe("recording");
    expect((await failure(call("dictation_start", {}))).code).toBe("busy");
    expect((await call("dictation_stop", {})).phase).toBe("transcribing");
    let s = await call("dictation_state", {});
    while (s.phase === "transcribing") s = await call("dictation_state", {});
    expect(s).toEqual({ phase: "done", text: mockDictation.text });
    expect((await call("dictation_state", {})).phase).toBe("idle");
  });

  it("reports a silent microphone and refuses while locked", async () => {
    mockDictation.installed.add("small");
    mockDictation.noisy = false;
    await call("dictation_start", {});
    const s = await call("dictation_stop", {});
    expect(s.phase === "error" && s.code).toBe("silent");
    mockDictation.noisy = true;
    await call("lock", {});
    expect((await failure(call("dictation_start", {}))).code).toBe("locked");
    expect((await call("unlock", { passphrase: MOCK_PASSPHRASE })).stage).toBe("unlocked");
  });
});
