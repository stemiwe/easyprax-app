# easyPrax

Practice software for psychotherapists: clients, sessions, invoices (PDF), statistics. Installed on your own
devices, end-to-end encrypted. Website: https://www.easyprax.at

**Deutsch:** easyPrax ist eine Praxissoftware für Psychotherapeut:innen. Die Daten liegen verschlüsselt auf Ihren
eigenen Geräten; der Sync-Server sieht nur verschlüsselte Daten. Der Quellcode ist offen (AGPL-3.0), damit jede:r
prüfen kann, was das Programm tut. Download und Pakete: https://www.easyprax.at

## What's here
- `client/` — the app: Tauri v2 shell (`client/src-tauri`), Svelte 5 UI (`client/src`), Rust crates in `client/crates`
  (`proto` protocol and crypto, `core` vault, database, sync, invoices, `docs` PDFs and mail, `platform`, `speech` dictation, `bridge`).
- `sync/` — the sync server. It stores and relays ciphertext only; it never sees keys or plain data.
- `meet/` — video calls (WebRTC, peer to peer) with a small signalling server.

## Build
- Rust (stable) and Node.js 22+.
- Tests: `cargo test --workspace`, `npm --prefix client ci && npm --prefix client run check && npm --prefix client test`.
- UI with mock data: `npm --prefix client run dev` (port 1420). App: `npm --prefix client run tauri build`.
- The ICD-10 catalogue (`client/src/assets/icd10.json`) is not included (third-party rights); the public file is empty,
  so diagnosis search shows no suggestions in your own builds.

## Security
Found a vulnerability? Please write to support@easyprax.at instead of opening a public issue.

## Licence
- Code: GNU Affero General Public License v3.0 or later (`LICENSE`). If you run a modified version as a service for
  others (e.g. a sync server), you must offer them its source code.
- Third-party parts: see `THIRD_PARTY.md`.
- "easyPrax" and the logo are the project's name and mark; forks please use their own name, logo, update endpoint
  and signing key (`client/src-tauri/tauri.conf.json`).

© 2026 Stefan Michael Weber (stemiwe), Wien
