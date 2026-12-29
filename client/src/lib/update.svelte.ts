// Self-update state shared by the banner (App.svelte) and Einstellungen → Über. The check runs in the Tauri shell (Rust);
// the UI only asks and shows. Startup check: quiet on any failure. Manual check: every failure is shown.

import { call } from "./api";
import type { UpdateChannel, UpdateInfo, UpdateStatus } from "./api";
import { checkText } from "./update";
import { errorText, refreshState } from "./state.svelte";

export const updates = $state<{
  current: string;
  info: UpdateInfo | null;        // a newer version, if the last check found one
  later: boolean;                 // "Später" clicked: banner hidden until the next start or manual check
  dialog: boolean;                // the "Jetzt aktualisieren" dialog is open
  status: UpdateStatus | null;    // while downloading / installing / after a failed install
  checking: boolean;
  channel: UpdateChannel;         // "rc" = this device also gets test versions (hidden switch in Einstellungen → Über)
}>({ current: "", info: null, later: false, dialog: false, status: null, checking: false, channel: "stable" });

/** Poll interval of the install progress in ms; tests set 0. */
export const updateTiming = { poll: 500 };

/** On start: no news is good news, and offline or "no release yet" is no news either. */
export async function checkOnStart(): Promise<void> {
  try {
    const c = await call("update_check", {});
    updates.current = c.current;
    updates.info = c.available;
  } catch {
    /* quiet by design */
  }
}

/** On every unlock: check quietly and bring the alert back if an update is available. */
export async function checkOnUnlock(): Promise<void> {
  try {
    const c = await call("update_check", {});
    updates.current = c.current;
    updates.channel = c.channel ?? updates.channel;
    updates.info = c.available;
    if (c.available) updates.later = false;
  } catch {
    /* quiet by design */
  }
}

/** "Nach Updates suchen": answers the line to show; a found update also brings the banner back. */
export async function checkNow(): Promise<{ ok: boolean; text: string }> {
  updates.checking = true;
  try {
    const c = await call("update_check", {});
    updates.current = c.current;
    updates.channel = c.channel ?? updates.channel;
    updates.info = c.available;
    updates.later = false;
    return { ok: true, text: checkText(c) };
  } catch (e) {
    return { ok: false, text: errorText(e) };
  } finally {
    updates.checking = false;
  }
}

/** Reads the device's channel; quiet on failure (stays "stable"). */
export async function loadChannel(): Promise<void> {
  try {
    updates.channel = (await call("update_channel", {})).channel;
  } catch {
    /* older shell or bridge: stable */
  }
}

/** Switches the channel; a found update may belong to the other channel, so it is dropped until the next check. */
export async function setChannel(channel: UpdateChannel): Promise<{ ok: boolean; text: string }> {
  try {
    updates.channel = (await call("update_channel_set", { channel })).channel;
    updates.info = null;
    return { ok: true, text: channel === "rc" ? "Dieses Gerät erhält jetzt auch Testversionen." : "Dieses Gerät erhält nur noch fertige Versionen." };
  } catch (e) {
    return { ok: false, text: errorText(e) };
  }
}

const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** After the user confirmed: download, verify, lock, install, restart. Resolves when it failed (status "error")
 *  or, in the browser mock, after the fake restart; the real app is gone by then. */
export async function installNow(): Promise<void> {
  updates.status = { phase: "downloading", downloaded: 0, total: null, error: "" };
  try {
    await call("update_install", {});
  } catch (e) {
    updates.status = { phase: "error", downloaded: 0, total: null, error: errorText(e) };
    return;
  }
  for (;;) {
    await wait(updateTiming.poll);
    let s: UpdateStatus;
    try {
      s = await call("update_status", {});
    } catch {
      continue; // the app may be on its way down for the restart
    }
    if (s.phase === "idle") {
      // only the mock gets here: it "restarted" (locked, new version)
      updates.status = null;
      updates.info = null;
      updates.dialog = false;
      await refreshState();
      return;
    }
    updates.status = s;
    if (s.phase === "error") return;
  }
}
