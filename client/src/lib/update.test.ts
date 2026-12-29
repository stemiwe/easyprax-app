import { beforeEach, describe, expect, it } from "vitest";
import { call } from "./api";
import type { ApiError, UpdateStatus } from "./api";
import { MOCK_PASSPHRASE, MOCK_VERSION, mockConfig, mockReset, mockUpdate } from "./mock";
import { checkText, compareVersions, noteBlocks, percent, progressText, tapCounter } from "./update";
import { checkNow, checkOnStart, checkOnUnlock, installNow, loadChannel, setChannel, updateTiming, updates } from "./update.svelte";
import { app } from "./state.svelte";

const status = (s: Partial<UpdateStatus>): UpdateStatus => ({ phase: "idle", downloaded: 0, total: null, error: "", ...s });

beforeEach(() => {
  Object.assign(mockConfig, { delay: 0, unlockDelay: 0, pairingDelay: 0, joinDelay: 0, syncDelay: 0 });
  updateTiming.poll = 0;
  mockReset({ stage: "unlocked" });
  Object.assign(updates, { current: "", info: null, later: false, dialog: false, status: null, checking: false, channel: "stable" });
});

describe("update helpers", () => {
  it("progress", () => {
    expect(percent(status({ phase: "downloading", downloaded: 500, total: 1000 }))).toBe(50);
    expect(percent(status({ phase: "downloading", downloaded: 500 }))).toBeNull();
    expect(percent(status({ phase: "installing" }))).toBe(100);
    expect(progressText(status({ phase: "downloading", downloaded: 1_500_000, total: 4_000_000 }))).toBe("Wird geladen: 1,5 MB von 4,0 MB");
    expect(progressText(status({ phase: "error", error: "kaputt" }))).toBe("kaputt");
    expect(progressText(status({}))).toBe("");
  });

  it("check text", () => {
    expect(checkText({ current: "0.1.0", channel: "stable", available: null })).toBe("easyPrax ist aktuell (Version 0.1.0).");
    expect(checkText({ current: "0.1.0", channel: "stable", available: { version: "0.2.0", prerelease: false, notes: "", date: null, installable: true } }))
      .toContain("Neue Version 0.2.0");
    expect(checkText({ current: "0.1.0", channel: "rc", available: { version: "0.2.0-rc.1", prerelease: true, notes: "", date: null, installable: true } }))
      .toBe("Neue Testversion 0.2.0-rc.1 verfügbar (installiert: 0.1.0).");
  });

  it("release notes: section headings, paragraphs and lists", () => {
    expect(noteBlocks("Kurz gesagt:\nzwei Dinge\n\nNeue Features\n- eins\n* zwei\n### Bugfixes\n- drei\nEnde")).toEqual([
      { kind: "p", text: "Kurz gesagt: zwei Dinge" },
      { kind: "h", text: "Neue Features" },
      { kind: "ul", items: ["eins", "zwei"] },
      { kind: "h", text: "Bugfixes" },
      { kind: "ul", items: ["drei"] },
      { kind: "p", text: "Ende" },
    ]);
    expect(noteBlocks("")).toEqual([]);
  });

  it("checkOnUnlock brings back a dismissed update alert", async () => {
    mockUpdate.offer = { version: "0.5.1", notes: "Neue Features\n- Test" };
    await checkOnStart();
    updates.later = true;
    await checkOnUnlock();
    expect(updates.info?.version).toBe("0.5.1");
    expect(updates.later).toBe(false);
  });
});

describe("update flow (mock)", () => {
  it("works in any stage, also locked", async () => {
    mockReset({ stage: "locked" });
    expect((await call("update_check", {})).available).toBeNull();
  });

  it("startup check is quiet on failure, manual check shows it", async () => {
    mockUpdate.fail = "Der Update-Server ist nicht erreichbar (offline?).";
    await checkOnStart();
    expect(updates.info).toBeNull();
    const r = await checkNow();
    expect(r).toEqual({ ok: false, text: "Der Update-Server ist nicht erreichbar (offline?)." });
  });

  it("manual check: up to date", async () => {
    const r = await checkNow();
    expect(r.ok).toBe(true);
    expect(r.text).toBe(`easyPrax ist aktuell (Version ${MOCK_VERSION}).`);
  });

  it("install needs a check first and a self-updating build", async () => {
    let e = await call("update_install", {}).catch((x: ApiError) => x);
    expect((e as ApiError).code).toBe("update_failed");
    mockUpdate.offer = { version: "0.2.0", notes: "- neu" };
    mockUpdate.installable = false;
    await checkOnStart();
    expect(updates.info?.installable).toBe(false);
    e = await call("update_install", {}).catch((x: ApiError) => x);
    expect((e as ApiError).code).toBe("update_failed");
  });

  it("found -> later -> manual check brings it back -> install locks and restarts", async () => {
    mockUpdate.offer = { version: "0.2.0", notes: "- neu" };
    await checkOnStart();
    expect(updates.info?.version).toBe("0.2.0");
    updates.later = true;
    await checkNow();
    expect(updates.later).toBe(false);

    const seen: string[] = [];
    const stop = setInterval(() => { if (updates.status) seen.push(updates.status.phase); }, 0);
    await installNow();
    clearInterval(stop);
    expect(updates.status).toBeNull();
    expect(updates.info).toBeNull();
    const st = await call("app_state", {});
    expect(st.stage).toBe("locked");          // vault locked before the install
    expect(st.version).toBe("0.2.0");
    expect(app.state?.stage).toBe("locked");  // the UI took the new state
    expect((await call("unlock", { passphrase: MOCK_PASSPHRASE })).stage).toBe("unlocked");
    expect((await call("update_check", {})).available).toBeNull();   // nothing newer any more
  });
});

describe("rc channel", () => {
  it("semver order like the Rust updater", () => {
    const sorted = ["0.1.3", "0.1.2", "0.1.3-rc.10", "0.1.3-rc.2", "0.1.3-rc.1", "0.2.0-rc.1", "0.1.3-beta"];
    expect([...sorted].sort(compareVersions)).toEqual(["0.1.2", "0.1.3-beta", "0.1.3-rc.1", "0.1.3-rc.2", "0.1.3-rc.10", "0.1.3", "0.2.0-rc.1"]);
    expect(compareVersions("0.1.3", "0.1.3")).toBe(0);
    expect(compareVersions("0.1.3+5", "0.1.3")).toBe(0);
    expect(compareVersions("0.1.0-mock", "0.1.0")).toBeLessThan(0);
  });

  it("hidden switch: 5 quick taps, a pause starts over", () => {
    const tap = tapCounter(5, 1500);
    expect([0, 100, 200, 300].map((t) => tap(t))).toEqual([false, false, false, false]);
    expect(tap(400)).toBe(true);
    expect(tap(500)).toBe(false);                // counting starts again
    const slow = tapCounter(5, 1500);
    expect([0, 1000, 2000, 5000, 5100, 5200, 5300].map((t) => slow(t))).toEqual([false, false, false, false, false, false, false]);
    expect(slow(5400)).toBe(true);               // 5 taps after the pause
  });

  it("stable is the default; switching on and off", async () => {
    await loadChannel();
    expect(updates.channel).toBe("stable");
    const on = await setChannel("rc");
    expect(on.ok).toBe(true);
    expect(updates.channel).toBe("rc");
    expect((await call("update_channel", {})).channel).toBe("rc");
    await setChannel("stable");
    expect((await call("update_channel", {})).channel).toBe("stable");
    const e = await call("update_channel_set", { channel: "beta" as "rc" }).catch((x: ApiError) => x);
    expect((e as ApiError).code).toBe("invalid");
  });

  it("stable devices never see an rc", async () => {
    mockUpdate.rcOffer = { version: "0.2.0-rc.1", notes: "" };
    expect((await call("update_check", {})).available).toBeNull();
    mockUpdate.offer = { version: "0.2.0-rc.1", notes: "" };   // even if the stable feed announced one by mistake
    expect((await call("update_check", {})).available).toBeNull();
  });

  it("rc devices take the higher feed; the final beats its rc", async () => {
    await setChannel("rc");
    mockUpdate.rcOffer = { version: "0.2.0-rc.1", notes: "" };
    let c = await call("update_check", {});
    expect(c.channel).toBe("rc");
    expect(c.available).toMatchObject({ version: "0.2.0-rc.1", prerelease: true });
    mockUpdate.offer = { version: "0.1.5", notes: "" };
    expect((await call("update_check", {})).available?.version).toBe("0.2.0-rc.1");
    mockUpdate.offer = { version: "0.2.0", notes: "" };
    c = await call("update_check", {});
    expect(c.available).toMatchObject({ version: "0.2.0", prerelease: false });
  });

  it("switching drops an update found on the other channel", async () => {
    await setChannel("rc");
    mockUpdate.rcOffer = { version: "0.2.0-rc.1", notes: "" };
    await checkNow();
    expect(updates.info?.version).toBe("0.2.0-rc.1");
    await setChannel("stable");
    expect(updates.info).toBeNull();
    const e = await call("update_install", {}).catch((x: ApiError) => x);
    expect((e as ApiError).code).toBe("update_failed");
  });
});
