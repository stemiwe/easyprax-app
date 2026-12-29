// Change detection of the rows in Einstellungen -> Sitzungen / Dienstleistungen (Ordered.svelte): the same list for
// "as loaded" and "as edited", so every editable column (also "Zeilen", field type/options, fee) counts. A column missing here is never saved.
export interface OrderedRow {
  text: string; counts: boolean; key: string; invoice_text: string; diag: boolean; title: string; sit: boolean;
  pub?: boolean; req?: boolean; nrows?: number | null;
  fieldType?: "text" | "select"; optionsText?: string; fee?: string;
}

export const rowSignature = (r: OrderedRow, position: number): string =>
  JSON.stringify([
    r.text.trim(), r.counts, r.key, r.invoice_text, r.diag, position, r.title, r.sit,
    !!r.pub, !!r.req, Number(r.nrows) || 12,
    r.fieldType ?? "text", (r.optionsText ?? "").trim(), (r.fee ?? "").trim(),
  ]);
