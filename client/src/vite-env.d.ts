/// <reference types="svelte" />
/// <reference types="vite/client" />
declare const __APP_VERSION__: string;
interface ImportMetaEnv {
  readonly VITE_CORE_BRIDGE?: string;
  readonly VITE_CORE_BRIDGE_TOKEN?: string;
  readonly VITE_CORE_BRIDGE_EXPORT_DIR?: string;
  /** Test builds only: another default sync server than https://sync.easyprax.at. */
  readonly VITE_SYNC_SERVER?: string;
}
