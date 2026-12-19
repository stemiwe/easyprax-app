// How a session kind is named in lists and selects: its short "Bezeichnung", else the first line of the
// "Dienstleistung" (older kinds have no label).
import type { SessionKind } from "./api";

export function kindLabel(k: Pick<SessionKind, "name"> & { label?: string } | null | undefined): string {
  if (!k) return "";
  const label = (k.label ?? "").trim();
  return label || (k.name ?? "").split("\n")[0].trim();
}
