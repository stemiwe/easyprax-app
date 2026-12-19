// Where the UI runs and a few constants.

/** True in a plain browser with the mock core (not in Tauri, not in a dev build wired to the real core). */
export const demo = !(typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) && !import.meta.env.VITE_CORE_BRIDGE;

export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** The sync server every new practice, pairing and recovery uses without asking (sync.easyprax.at on the meet box).
 *  Another address only under "Erweitert". Test builds may point it elsewhere with VITE_SYNC_SERVER. */
export const DEFAULT_SERVER_URL: string = import.meta.env.VITE_SYNC_SERVER || "https://sync.easyprax.at";

export const MIN_PASSPHRASE = 12;
