// Insurer application datasheet ("Datenblatt zum Erstantrag / Folgeantrag").
// All content comes from data.json as plain data, never evaluated as Typst source.
#let d = json("data.json")
#let ink = rgb("#222222")
#let grey = rgb("#555555")
#let light_rule = 0.5pt + rgb("#cccccc")

#let lh(factor, body) = {
  let half = (factor - 1.164) / 2
  set text(top-edge: (0.928 + half) * 1em, bottom-edge: -(0.236 + half) * 1em)
  body
}
#let lines(items) = items.filter(l => l != "").join(linebreak())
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

#let data_table(rows) = {
  table(
    columns: (58mm, 1fr),
    stroke: none,
    align: (left + top, left + top),
    inset: (x, y) => (left: 0pt, right: if x == 0 { 3mm } else { 0pt }, top: 1.8mm, bottom: 1.8mm),
    ..rows.map(r => (text(fill: grey, r.at(0)), lines(r.at(1)), table.hline(stroke: light_rule))).flatten(),
  )
}

#set document(title: d.title)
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
#set par(leading: 0pt, spacing: 9pt, justify: false)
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
  v(10mm)
}

#block(below: 4mm, text(weight: "bold", size: 12.5pt, d.title))

#block(
  width: 100%,
  fill: rgb("#f4f4f4"),
  stroke: (left: 2pt + rgb("#888888"), rest: 0.5pt + rgb("#d8d8d8")),
  radius: 2pt,
  inset: (x: 3.5mm, y: 2.5mm),
  below: 6mm,
  lh(1.4, text(size: 8.5pt, fill: ink, d.disclaimer)),
)

#for section in d.sections {
  block(above: 5mm, below: 2mm, breakable: false, text(weight: "bold", size: 10pt, section.heading))
  data_table(section.rows)
}

#if d.date != "" {
  v(8mm)
  block(d.date)
}

#if d.head.signature != none {
  v(8mm)
  align(if d.head.signature_align == "center" { center } else if d.head.signature_align == "right" { right } else { left }, image(d.head.signature, width: 60mm))
}
