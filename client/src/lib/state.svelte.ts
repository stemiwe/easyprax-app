// What the whole UI shares: the app stage, the practice (for wording and defaults), the sync status and the
// toasts. Everything loaded from the core lives in component state or here and is dropped when the app locks.

import { call, get, list as apiList, save as apiSave, remove as apiRemove } from "./api";
import type { ApiError, AppState, Commands, Id, Practice, RecordType, RecordTypes, SyncStatus } from "./api";
import { term as termFor } from "./term";

export interface Toast { id: number; text: string; kind: "ok" | "error" }

export const app = $state<{
  ready: boolean;
  state: AppState | null;
  practice: Practice | null;
  sync: SyncStatus | null;
  toasts: Toast[];
}>({ ready: false, state: null, practice: null, sync: null, toasts: [] });

/** Text of an error for the user: the core's German `message`, else a general line. */
export function errorText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e && typeof (e as ApiError).message === "string" && (e as ApiError).message) {
    return (e as ApiError).message;
  }
  if (typeof e === "string" && e) return e;
  return "Das hat nicht geklappt. Bitte noch einmal versuchen.";
}

export function errorCode(e: unknown): string {
  return e && typeof e === "object" && "code" in e ? String((e as ApiError).code) : "";
}

let toastId = 0;
export function toast(text: string, kind: "ok" | "error" = "ok", ms = 5000): void {
  const id = ++toastId;
  app.toasts.push({ id, text, kind });
  if (app.toasts.length > 3) app.toasts.splice(0, app.toasts.length - 3); // quick actions must not bury the page
  setTimeout(() => dismissToast(id), kind === "error" ? Math.max(ms, 9000) : ms);
}
export function dismissToast(id: number): void {
  const i = app.toasts.findIndex((t) => t.id === id);
  if (i >= 0) app.toasts.splice(i, 1);
}

/** Takes a new app state; leaving "unlocked" drops everything that was loaded. */
export function setAppState(next: AppState): void {
  const was = app.state?.stage;
  app.state = next;
  app.ready = true;
  if (next.stage !== "unlocked") {
    app.practice = null;
    app.sync = null;
    if (was === "unlocked") app.toasts.splice(0);
  }
}

export async function refreshState(): Promise<void> {
  try {
    setAppState(await call("app_state", {}));
  } catch {
    app.ready = true;
  }
}

/** A core command; when the core says "locked" the unlock screen comes up. */
export async function core<C extends keyof Commands>(cmd: C, args: Commands[C]["args"]): Promise<Commands[C]["result"]> {
  try {
    return await call(cmd, args);
  } catch (e) {
    if (errorCode(e) === "locked" && app.state?.stage === "unlocked") void refreshState();
    throw e;
  }
}

async function guarded<T>(p: Promise<T>): Promise<T> {
  try {
    return await p;
  } catch (e) {
    if (errorCode(e) === "locked" && app.state?.stage === "unlocked") void refreshState();
    throw e;
  }
}
export const list = <T extends RecordType>(type: T, opts: Omit<Commands["list"]["args"], "type"> = {}) => guarded(apiList(type, opts));
export const load = <T extends RecordType>(type: T, id?: Id) => guarded(get(type, id));
export const save = <T extends RecordType>(type: T, fields: Partial<RecordTypes[T]>, id?: Id) => guarded(apiSave(type, fields, id));
export const remove = (type: RecordType, id: Id) => guarded(apiRemove(type, id));

export async function loadPractice(): Promise<Practice> {
  const p = await load("practice");
  app.practice = p;
  return p;
}

export async function refreshSync(): Promise<void> {
  if (app.state?.stage !== "unlocked") return;
  try {
    app.sync = await core("sync_status", {});
  } catch {
    /* shown as unknown until the next poll */
  }
}

/** UI text in the practice's wording (Klient:in or Patient:in). */
export function term(text: string): string {
  return termFor(text, app.practice?.terminology);
}
