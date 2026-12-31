# Third-party parts

- Rust and npm dependencies: their own licences (MIT, Apache-2.0, BSD, ISC, MPL-2.0, …), listed in `Cargo.lock` and `client/package-lock.json`.
- Fonts in `client/crates/docs/fonts/`: DejaVu (Bitstream Vera licence), Open Sans, Source Sans 3, Comfortaa, Libertinus Serif
  (SIL Open Font License 1.1), Roboto (Apache-2.0); full texts in `client/crates/docs/fonts/LICENSE`.
- `client/crates/core/src/woerter.txt`: derived from german-nouns (Wiktionary) and FrequencyWords (OpenSubtitles), CC BY-SA 4.0;
  details in `client/crates/core/src/woerter.LICENSE.md`.
- `client/crates/core/data/de_AT.{dic,aff}.zst`: German (Austria) Hunspell dictionary derived from LibreOffice `de_AT_frami`
  (igerman98 + Franz Michael Baumann addon, GPLv2/GPLv3) extended with Austrian psychotherapy terms; details in `client/crates/core/data/de_AT.LICENSE.md`.
- ICD-10 catalogue: not included in this repository (see `README.md`).
