// Source of tables.pdf: typst compile tables.typ
#set page(paper: "a5", flipped: true, margin: 1.5cm)
#set text(size: 10pt)
#let data(from, to) = range(from, to).map(i => (
  [M#i], [≤ #(i * 10)], [#i,5], [±#i], [—],
)).flatten()
#let header = (
  table.cell(rowspan: 2)[Grade], table.cell(rowspan: 2)[Size], table.cell(colspan: 3)[Limits],
  [Low], [High], [Mean],
)
Table 1 — Continued on the next page
#table(columns: (3cm,) * 5, align: center, ..header, ..data(1, 9))
#pagebreak()
#table(columns: (3cm,) * 5, align: center, ..header, ..data(9, 13))
#pagebreak()
Table 2 — Same header, but a different table
#table(columns: (3cm,) * 5, align: center, ..header,
  table.cell(rowspan: 2)[Both], [10], [1,25], [2,5], [3], [20], [4], [5], [6],
  table.cell(colspan: 5)[A note across the whole table])
#pagebreak()
No table here, only text.
