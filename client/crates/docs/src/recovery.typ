// Recovery sheet of easyPrax 2 (design section 4): one A4 page to print and keep.
// All content comes from data.json and is only ever used as a string value.
#let d = json("data.json")
#let ink = rgb("#222222")
#let grey = rgb("#555555")

#set document(title: "easyPrax Wiederherstellungsschlüssel")
#set page(paper: "a4", margin: (top: 22mm, bottom: 18mm, x: 24mm))
#set text(font: "DejaVu Sans", size: 10.5pt, fill: ink, lang: "de", region: "AT", hyphenate: false)
#set par(leading: 0.62em, spacing: 1.1em, justify: false)
#let heading2(t) = block(above: 7mm, below: 3mm, text(weight: "bold", size: 12pt, t))

#text(size: 10pt, fill: grey, "easyPrax")
#v(-1mm)
#text(weight: "bold", size: 22pt, "Wiederherstellungsschlüssel")

#v(2mm)
#grid(
  columns: (28mm, 1fr),
  row-gutter: 2.2mm,
  text(fill: grey, "Praxis:"), text(weight: "bold", d.practice_name),
  text(fill: grey, "Erstellt am:"), d.date,
  text(fill: grey, "Praxis-ID:"), text(font: "DejaVu Sans Mono", size: 9.5pt, d.practice_id),
)

#v(6mm)
#block(
  width: 100%,
  stroke: 1pt + ink,
  radius: 2mm,
  inset: (x: 5mm, y: 6mm),
  align(center, {
    set text(font: "DejaVu Sans Mono", weight: "bold", size: 19pt)
    // Numbered like the boxes in the app (1–14), so a group is easy to find when typing it in.
    grid(
      columns: 7,
      column-gutter: 4.2mm,
      row-gutter: 5mm,
      ..d.groups.enumerate().map(((i, g)) => stack(
        spacing: 1.2mm,
        text(font: "DejaVu Sans", weight: "regular", size: 8pt, fill: grey, str(i + 1)),
        g,
      ))
    )
  }),
)

#v(5mm)
#grid(
  columns: (1fr, 46mm),
  column-gutter: 8mm,
  {
    heading2("Wofür ist dieses Blatt?")
    par[Ihre Praxisdaten sind auf Ihren Geräten verschlüsselt. Mit diesem Schlüssel stellen Sie Ihre Daten wieder her, wenn Sie kein eingerichtetes Gerät mehr haben, zum Beispiel nach Verlust, Diebstahl oder einem Defekt.]
    heading2("So verwenden Sie den Schlüssel")
    enum(
      spacing: 0.9em,
      [Installieren Sie easyPrax auf dem neuen Gerät.],
      [Wählen Sie beim ersten Start „Mit Wiederherstellungsschlüssel einrichten“.],
      [Tippen Sie die 14 Gruppen ab. Einen Tippfehler erkennt die App sofort.],
      [Legen Sie ein Passwort für das neue Gerät fest. Danach werden Ihre Daten geladen.],
    )
  },
  align(center, {
    v(7mm)
    image("qr.svg", width: 46mm)
    v(-1mm)
    text(size: 8.5pt, fill: grey, "Schlüssel als QR-Code")
  }),
)

#heading2("Wichtig")
#block(
  width: 100%,
  fill: rgb("#f1f1ee"),
  radius: 2mm,
  inset: 5mm,
  {
    set par(spacing: 0.9em)
    par(text(weight: "bold", "Bewahren Sie dieses Blatt bei Ihren wichtigen Papieren auf. Nicht fotografieren, nicht digital speichern."))
    par[Wer dieses Blatt hat, kann Ihre Praxisdaten lesen. Geben Sie es nicht aus der Hand.]
    par[Ohne ein eingerichtetes Gerät und ohne dieses Blatt kann niemand Ihre Daten wiederherstellen, auch der Betreiber von easyPrax nicht.]
  },
)
