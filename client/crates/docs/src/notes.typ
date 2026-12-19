// Session notes of one client ("Sitzungsprotokolle"): every session with its texts, oldest first.
// All content comes from data.json and is only ever used as a string value.
#let d = json("data.json")
#let ink = rgb("#222222")
#let grey = rgb("#555555")

// Text as runs from `rich.rs` (bold / italic / underline, line breaks).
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

#set document(title: "Sitzungsprotokolle")
#set page(
  paper: "a4",
  margin: (top: 20mm, bottom: 20mm, x: 22mm),
  footer: context [
    #set text(size: 8pt, fill: grey)
    #d.client · #d.scope #h(1fr) Seite #counter(page).display() von #counter(page).final().first()
  ],
)
#set text(font: "DejaVu Sans", size: 10pt, fill: ink, lang: "de", region: "AT", hyphenate: false)
#set par(leading: 0.6em, spacing: 0.9em, justify: false)

#if d.practice != "" { text(size: 9pt, fill: grey, d.practice) }
#v(-1mm)
#text(weight: "bold", size: 18pt, "Sitzungsprotokolle")

#grid(
  columns: (32mm, 1fr),
  row-gutter: 2mm,
  ..d.head.map(((k, v)) => (text(fill: grey, k), v)).flatten(),
)

#for s in d.sessions {
  block(above: 7mm, below: 2.5mm, breakable: false, {
    text(weight: "bold", size: 11.5pt, s.title)
    if s.meta != "" { h(3mm); text(size: 9pt, fill: grey, s.meta) }
    v(-2mm)
    line(length: 100%, stroke: 0.5pt + grey)
  })
  if s.entries.len() == 0 {
    text(fill: grey, style: "italic", "Keine Notizen.")
  }
  for e in s.entries {
    block(above: 3mm, below: 1mm, text(weight: "bold", size: 9.5pt, e.label))
    par(rich(e.runs))
  }
}
#if d.sessions.len() == 0 { v(8mm); text(fill: grey, "Keine Sitzungen.") }
