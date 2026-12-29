// Performance statement ("Leistungsnachweis" / "Leistungsnachweis für die Krankenkasse").
// Never contains prices or amounts. All content comes from data.json as plain data.
#let d = json("data.json")
#let ink = rgb("#222222")
#let grey = rgb("#555555")
#let rule = 0.75pt + ink
#let light_rule = 0.5pt + rgb("#bbbbbb")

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

#block(grid(
  columns: (1fr, auto),
  column-gutter: 6mm,
  text(weight: "bold", d.title),
  align(right, text(weight: "bold", d.period)),
))
#block(above: 2.5mm, line(length: 100%, stroke: rule))

#v(10mm)
#block(lh(1.45, text(fill: grey, "für:") + linebreak() + lines(d.recipient)))

#if d.insurer_variant {
  v(8mm)
  block(lh(1.5, {
    if d.diagnoses.len() == 0 {
      kv(52mm, (("Diagnose(n) nach ICD-10:", "–"),))
    } else {
      text(fill: grey, "Diagnose(n) nach ICD-10:") + linebreak() + lines(d.diagnoses)
    }
  }))
}

#v(10mm)
#table(
  columns: (32mm, 1fr, 34mm),
  stroke: none,
  align: (left + top, left + top, right + top),
  inset: (x, y) => (
    left: 0pt,
    right: if x < 2 { 3mm } else { 0pt },
    top: if y == 0 { 2mm } else { 1.8mm },
    bottom: if y == 0 { 2mm + 0.75pt } else { 1.8mm },
  ),
  table.header(..("Datum", "Leistung", "Dauer").map(t => text(weight: "bold", t))),
  table.hline(stroke: rule),
  ..if d.rows.len() == 0 {
    (table.cell(colspan: 3, text(fill: grey, "Keine Sitzungen in diesem Zeitraum.")),)
  } else {
    d.rows.map(r => (r.date, r.service, r.duration, table.hline(stroke: light_rule))).flatten()
  },
  table.hline(stroke: rule),
  text(weight: "bold", d.row_count_label), [], text(weight: "bold", d.total_duration),
)

#if d.insurer_variant and d.summary.len() > 0 {
  v(8mm)
  table(
    columns: (1fr, 24mm, 34mm),
    stroke: none,
    align: (left + top, right + top, right + top),
    inset: (x, y) => (
      left: 0pt,
      right: if x < 2 { 3mm } else { 0pt },
      top: if y == 0 { 2mm } else { 1.8mm },
      bottom: if y == 0 { 2mm + 0.75pt } else { 1.8mm },
    ),
    table.header(..("Art der Leistung", "Anzahl", "Dauer").map(t => text(weight: "bold", t))),
    table.hline(stroke: rule),
    ..d.summary.map(s => (s.service, str(s.count), s.duration, table.hline(stroke: light_rule))).flatten(),
  )
}

#v(10mm)
#block(lh(1.5, {
  if d.method != none {
    par(kv(48mm, (("Psychotherapiemethode:", d.method),)))
  }
  par("Hiermit wird bestätigt, dass die angeführten Leistungen in Anspruch genommen wurden.")
  if d.date != "" {
    par(d.date)
  }
}))

#if d.head.signature != none {
  v(8mm)
  align(if d.head.signature_align == "center" { center } else if d.head.signature_align == "right" { right } else { left }, image(d.head.signature, width: 60mm))
}
