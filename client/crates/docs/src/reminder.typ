// Payment reminder ("Zahlungserinnerung" / "1. Mahnung" / "2. Mahnung") matching easyPrax invoice style.
// All content comes from data.json and is only ever used as data, never evaluated.
#let d = json("data.json")
#let ink = rgb("#222222")
#let grey = rgb("#555555")
#let rule = 0.75pt + ink

#let lh(factor, body) = {
  let half = (factor - 1.164) / 2
  set text(top-edge: (0.928 + half) * 1em, bottom-edge: -(0.236 + half) * 1em)
  body
}
#let lines(items) = items.filter(l => l != "").join(linebreak())
#let kv(width, rows) = rows.map(r => box(width: width, r.at(0)) + r.at(1)).join(linebreak())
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
  margin: (top: d.head.margin_top * 1mm + 6pt, right: 20mm + 6pt, bottom: d.head.margin_bottom * 1mm + 6pt, left: 22mm + 6pt),
  background: if d.head.letterhead_image != none {
    image(d.head.letterhead_image, width: 100%, height: 100%)
  },
)
#set text(
  font: d.head.font, size: 10pt, fill: ink, lang: "de", region: "AT", hyphenate: false,
  top-edge: 0.928em, bottom-edge: -0.236em,
)
#set par(leading: 0pt, spacing: 10pt, justify: false)
#set block(spacing: 0pt)

#if d.head.show_head {
  grid(
    columns: (1fr, 62mm),
    lh(1.45, {
      d.head.letterhead.enumerate().map(((i, l)) => if i == 0 { text(size: 12pt, rich(l)) } else { rich(l) }).join(linebreak())
    }),
    align(right, {
      set text(size: 8.5pt, fill: grey)
      if d.head.logo != none {
        block(below: 4mm, image(d.head.logo, width: 26mm))
      }
      rich(d.head.registration_note)
    }),
  )
  v(12mm)
}

#if d.recipient.len() > 0 {
  block(lh(1.45, lines(d.recipient)))
  v(10mm)
}

#block(grid(
  columns: (1fr, auto),
  column-gutter: 6mm,
  text(weight: "bold", d.subject),
  align(right, text(weight: "bold", d.date)),
))
#block(above: 2.5mm, line(length: 100%, stroke: rule))

#v(8mm)
#block(lh(1.5, {
  if d.salutation != "" {
    par(d.salutation)
  }
  for p in d.body {
    par(rich(p))
  }
}))

#v(10mm)
#table(
  columns: (1fr, 30mm, 34mm, auto),
  stroke: none,
  align: (left + top, left + top, left + top, right + top),
  inset: (x, y) => (
    left: 0pt,
    right: if x < 3 { 3mm } else { 0pt },
    top: if y == 0 { 2mm } else { 2.5mm },
    bottom: if y == 0 { 2mm + 0.75pt } else { 2.5mm },
  ),
  table.header(..("Rechnung", "vom", "fällig seit", "Betrag").map(t => text(weight: "bold", t))),
  table.hline(stroke: rule),
  "Nr. " + d.invoice_number, d.invoice_date, d.original_due_date, "€ " + d.invoice_amount,
  ..if d.has_fee {
    ([], [], "Mahnspesen", "€ " + d.fee_amount)
  } else { () },
  table.hline(stroke: rule),
  [], [], text(weight: "bold", "Offener Betrag"), text(weight: "bold", "€ " + d.total_amount),
)

#v(8mm)
#if d.pay_rows.len() > 0 {
  block(lh(1.5, par(kv(40mm, d.pay_rows))))
}

#if d.head.signature != none {
  v(10mm)
  align(if d.head.signature_align == "center" { center } else if d.head.signature_align == "right" { right } else { left }, image(d.head.signature, width: 60mm))
}
