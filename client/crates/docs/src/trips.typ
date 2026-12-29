// Mileage & per-diem log ("Fahrtenbuch") in landscape A4.
// Contains zero client names. All content comes from data.json as plain data.
#let d = json("data.json")
#let ink = rgb("#222222")
#let grey = rgb("#555555")
#let rule = 0.75pt + ink
#let light_rule = 0.5pt + rgb("#bbbbbb")

#set document(title: "Fahrtenbuch " + str(d.year))
#set page(
  paper: "a4",
  flipped: true,
  margin: (top: 16mm, bottom: 18mm, x: 18mm),
  footer: context [
    #set text(size: 8pt, fill: grey)
    #if d.practice_name != "" { d.practice_name + " · " }Fahrtenbuch #d.year #h(1fr) Seite #counter(page).display() von #counter(page).final().first()
  ],
)
#set text(font: "DejaVu Sans", size: 8.5pt, fill: ink, lang: "de", region: "AT", hyphenate: false)
#set par(leading: 0.55em, spacing: 0.8em, justify: false)
#set block(spacing: 0pt)

#if d.practice_name != "" {
  block(below: 2mm, text(size: 9pt, fill: grey, d.practice_name))
}

#block(grid(
  columns: (1fr, auto),
  column-gutter: 6mm,
  text(weight: "bold", size: 13pt, "Fahrtenbuch " + str(d.year)),
  align(right + bottom, text(weight: "bold", size: 9.5pt, "Stand " + d.created_date)),
))
#block(above: 2.5mm, line(length: 100%, stroke: rule))

#v(6mm)
#table(
  columns: (22mm, 1fr, 1fr, 16mm, 16mm, 22mm, 28mm, 22mm),
  stroke: none,
  align: (left + top, left + top, left + top, right + top, right + top, right + top, left + top, right + top),
  inset: (x, y) => (
    left: 0pt,
    right: if x < 7 { 2.5mm } else { 0pt },
    top: if y == 0 { 2mm } else { 1.8mm },
    bottom: if y == 0 { 2mm + 0.75pt } else { 1.8mm },
  ),
  table.header(..("Datum", "Strecke", "Zweck", "km", "€/km", "km-Geld (€)", "Zeit", "Taggeld (€)").map(t => text(weight: "bold", t))),
  table.hline(stroke: rule),
  ..if d.rows.len() == 0 {
    (table.cell(colspan: 8, text(fill: grey, "Keine Fahrten in diesem Jahr.")),)
  } else {
    d.rows.map(r => (
      r.date,
      r.route,
      r.purpose,
      r.km,
      r.rate,
      r.km_money,
      r.time_str,
      r.per_diem,
      table.hline(stroke: light_rule),
    )).flatten()
  },
  table.hline(stroke: rule),
  text(weight: "bold", "Summe"),
  text(weight: "bold", d.trip_count_label),
  [],
  text(weight: "bold", d.total_km),
  [],
  text(weight: "bold", d.total_km_money),
  [],
  text(weight: "bold", d.total_per_diem),
)

#v(6mm)
#block(text(size: 8.5pt, "Kilometergeld: " + d.total_km + " km, zusammen " + d.total_km_money + " €. Taggeld: " + d.total_per_diem + " €."))
#if d.per_diem_note != "" {
  block(above: 2mm, text(size: 8pt, fill: grey, d.per_diem_note))
}
