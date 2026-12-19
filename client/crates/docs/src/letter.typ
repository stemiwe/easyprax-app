// A short letter on the practice letterhead (Zeitbestätigung, Informationen für Klient:in): the head like the
// invoice, a date, a heading, paragraphs of plain text and the stamp / signature.
// All content comes from data.json and is only ever used as a string value, never evaluated.
#let d = json("data.json")
#let ink = rgb("#222222")
#let grey = rgb("#555555")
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
#set page(paper: "a4", margin: (top: 20mm + 6pt, right: 20mm + 6pt, bottom: 18mm + 6pt, left: 22mm + 6pt))
#set text(font: d.font, size: 10.5pt, fill: ink, lang: "de", region: "AT", hyphenate: false)
#set par(leading: 0.65em, spacing: 1.1em, justify: false)

#grid(
  columns: (1fr, 62mm),
  {
    set par(leading: 0.55em)
    d.letterhead.enumerate().map(((i, l)) => if i == 0 { text(size: 12pt, rich(l)) } else { rich(l) }).join(linebreak())
  },
  align(right, {
    set text(size: 8.5pt, fill: grey)
    if d.logo != none {
      block(below: 4mm, image(d.logo, width: 26mm))
    }
    rich(d.registration_note)
  }),
)

#v(16mm)
#if d.date != "" { align(right, d.date) }
#v(6mm)
#block(below: 8mm, text(weight: "bold", size: 15pt, d.title))

#for p in d.paragraphs {
  par(p.join(linebreak()))
}

#if d.signature != none {
  v(10mm)
  align(if d.signature_align == "center" { center } else if d.signature_align == "right" { right } else { left }, image(d.signature, width: 60mm))
}
