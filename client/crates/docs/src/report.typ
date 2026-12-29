// Letter / Befund / Bericht PDF matching easyPrax style.
// All content comes from data.json as plain data, never evaluated as Typst source.
#let d = json("data.json")
#let ink = rgb("#222222")
#let grey = rgb("#555555")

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

#set document(title: d.title)
#set page(
  paper: "a4",
  margin: (top: d.head.margin_top * 1mm + 6pt, right: 20mm + 6pt, bottom: d.head.margin_bottom * 1mm + 6pt, left: 22mm + 6pt),
  background: if d.head.letterhead_image != none {
    image(d.head.letterhead_image, width: 100%, height: 100%)
  },
)
#set text(
  font: d.head.font, size: 10.5pt, fill: ink, lang: "de", region: "AT", hyphenate: false,
  top-edge: 0.928em, bottom-edge: -0.236em,
)
#set par(leading: 0pt, spacing: 10.5pt, justify: false)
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
  v(8mm)
}

#if d.date != "" {
  block(align(right, d.date))
  v(6mm)
}

#if d.title != "" {
  block(below: 8mm, text(weight: "bold", size: 13pt, d.title))
}

#block(lh(1.5, {
  for p in d.body {
    par(rich(p))
  }
}))

#if d.head.signature != none {
  v(10mm)
  align(if d.head.signature_align == "center" { center } else if d.head.signature_align == "right" { right } else { left }, image(d.head.signature, width: 60mm))
}

#if d.footer_note != none {
  v(8mm)
  block(lh(1.4, text(size: 8.5pt, fill: grey, d.footer_note)))
}
