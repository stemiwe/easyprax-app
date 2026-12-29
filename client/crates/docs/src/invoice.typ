// Invoice of easyPrax 2. Layout and wording follow the Django app (templates/praxis/pdf_base.html and
// invoice_pdf.html); the measures are the CSS ones (1px = 0.75pt, body margin 8px = 6pt).
// All content comes from data.json and is only ever used as a string value, never evaluated.
#let d = json("data.json")
// Below 1 when the invoice did not fit on one page: everything (fonts, gaps, images) is set smaller.
#let s = d.at("scale", default: 1.0)
#let ink = rgb("#222222")
#let grey = rgb("#555555")
#let rule = 0.75pt + ink

// CSS line-height: the line box is `factor` em high with the text centred in it (DejaVu Sans: ascent 0.928,
// descent 0.236 em, so `normal` is 1.164).
#let lh(factor, body) = {
  let half = (factor - 1.164) / 2
  set text(top-edge: (0.928 + half) * 1em, bottom-edge: -(0.236 + half) * 1em)
  body
}
// Lines of text under each other, empty ones left out (an empty <div> has no height).
#let lines(items) = items.filter(l => l != "").join(linebreak())
// Label and value like `<span class="k">` (inline-block of fixed width).
#let kv(width, rows) = rows.map(r => box(width: width, r.at(0)) + r.at(1)).join(linebreak())
// Free text as runs from `rich.rs`.
#let rich(runs) = {
  for r in runs {
    if r.br {
      linebreak()
    } else {
      let c = text(weight: if r.b { "bold" } else { "regular" }, style: if r.i { "italic" } else { "normal" }, r.t)
      if r.u { underline(c) } else { c }
    }
  }
}

#set document(title: d.doc_title)
#set page(
  paper: "a4",
  margin: (top: d.margin_top * 1mm + 6pt, right: 20mm + 6pt, bottom: d.margin_bottom * 1mm + 6pt, left: 22mm + 6pt),
  background: if d.at("letterhead_image", default: none) != none {
    image(d.letterhead_image, width: 100%, height: 100%)
  },
)
#set text(
  font: d.font, size: 10pt * s, fill: ink, lang: "de", region: "AT", hyphenate: false,
  top-edge: 0.928em, bottom-edge: -0.236em,
)
#set par(leading: 0pt, spacing: 10pt * s, justify: false)
#set block(spacing: 0pt)

#if d.show_head {
  grid(
    columns: (1fr, 62mm * s),
    lh(1.45, {
      d.letterhead.enumerate().map(((i, l)) => if i == 0 { text(size: 12pt * s, rich(l)) } else { rich(l) }).join(linebreak())
    }),
    align(right, {
      set text(size: 8.5pt * s, fill: grey)
      if d.logo != none {
        block(below: 4mm * s, image(d.logo, width: 26mm * s))
      }
      rich(d.registration_note)
    }),
  )
  v(12mm * s)
}

// (blocks, so that no paragraph spacing adds to the fixed gaps between the parts)
// Number left, date right-aligned, a rule across the full width below (Stefan 2026-12-08).
#block(grid(columns: (1fr, auto), column-gutter: 6mm,
  text(weight: "bold", d.title + " Nr. " + d.number), align(right, text(weight: "bold", d.date))))
#block(above: 2.5mm * s, line(length: 100%, stroke: rule))
#if d.at("storno_ref", default: none) != none {
  block(above: 2.5mm * s, text(size: 9.5pt * s, fill: grey, d.storno_ref))
}
#if d.at("cancel_reason", default: none) != none {
  block(above: 1.5mm * s, text(size: 9.5pt * s, fill: grey, "Grund: " + d.cancel_reason))
}

#v(10mm * s)
#block(lh(1.45, text(fill: grey, "Empfänger:in:") + linebreak() + lines(d.recipient)))

#v(14mm * s)
#let has_vat = d.at("has_vat", default: false)
#if has_vat {
  table(
    columns: (93.1pt * s, 104.8pt * s, 1fr, auto),
    stroke: none,
    align: (left + top, left + top, left + top, right + top),
    inset: (x, y) => (
      left: 0pt,
      right: if x < 3 { 3mm * s } else { 0pt },
      top: if y == 0 { 2mm * s } else if y == 2 { 2.5mm * s + 0.75pt } else if y == 3 { 0.8mm * s } else if y == 4 { 2mm * s } else { 2.5mm * s },
      bottom: if y == 0 { 2mm * s + 0.75pt } else if y == 2 or y == 3 { 1mm * s } else { 2.5mm * s },
    ),
    table.header(..("Datum", "Dauer", "Dienstleistung", "Kosten").map(t => text(weight: "bold", t))),
    table.hline(stroke: rule),
    d.service_date, lines(d.duration), lines(d.service), d.net_amount,
    table.hline(stroke: rule),
    [], [], "Nettobetrag", d.net_amount,
    [], [], "zuzüglich " + d.vat_rate_label + " % USt", d.vat_amount,
    table.hline(stroke: 0.5pt + grey),
    [], [], text(weight: "bold", "Gesamtbetrag (Brutto)"), text(weight: "bold", d.amount),
  )
} else {
  table(
    columns: (93.1pt * s, 104.8pt * s, 1fr, auto),
    stroke: none,
    align: (left + top, left + top, left + top, right + top),
    // the 1px borders of the HTML table take part in the row heights
    inset: (x, y) => (
      left: 0pt,
      right: if x < 3 { 3mm * s } else { 0pt },
      top: if y == 0 { 2mm * s } else if y == 2 { 2.5mm * s + 0.75pt } else { 2.5mm * s },
      bottom: if y == 0 { 2mm * s + 0.75pt } else { 2.5mm * s },
    ),
    table.header(..("Datum", "Dauer", "Dienstleistung", "Kosten").map(t => text(weight: "bold", t))),
    table.hline(stroke: rule),
    d.service_date, lines(d.duration), lines(d.service), d.amount,
    table.hline(stroke: rule),
    [], [], text(weight: "bold", "Gesamtbetrag"), text(weight: "bold", d.amount),
  )
}

#v(10mm * s)
#block(lh(1.5, {
  if d.notes.len() > 0 {
    par(kv(48mm * s, d.notes))
  }
  if d.kind_text.len() > 0 {
    par(rich(d.kind_text))
  }
  if d.diagnosis_paragraph != none {
    par("ICD-10 Diagnose(n): " + d.diagnosis_paragraph)
  }
  if d.kind_note != none {
    par(d.kind_note)
  }
  if d.vat_note.len() > 0 {
    par(rich(d.vat_note))
  }
}))

#v(8mm * s)
#block(lh(1.5, {
  if d.at("storno_notice", default: none) != none {
    par(d.storno_notice)
  }
  if d.pay_text.len() > 0 {
    par(rich(d.pay_text))
  }
  if d.pay_rows.len() > 0 {
    let rows = par(kv(40mm * s, d.pay_rows))
    if d.at("qr", default: none) != none {
      // EPC QR code for banking apps beside the payment details, flush with the right edge of the invoice
      grid(columns: (1fr, auto), column-gutter: 6mm, align: (left + top, right + top), rows, image(d.qr, width: 28mm * s))
    } else {
      rows
    }
  }
  if d.at("due_date_text", default: none) != none {
    par(rich(d.due_date_text))
  }
  if d.no_cash_register_receipt {
    block(above: 8pt * s, below: 10pt * s, text(size: 8pt * s, fill: rgb("#666666"), "Kein Registrierkassenbeleg."))
  }
  if d.invoice_text.len() > 0 {
    par(rich(d.invoice_text))
  }
}))

#if d.signature != none {
  v(8mm * s)
  align(if d.signature_align == "center" { center } else if d.signature_align == "right" { right } else { left }, image(d.signature, width: 60mm * s))
}
