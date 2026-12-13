// page runs twice, from two calls, and makes a doc each time. Its call to fill is alike
// both times (the same call, given a doc made at the same place from the same title), so the
// second reuses the first's walk (Rule 5.1). The update must still land on the second doc.
export function onPrint(title: string) {
  const front = page(title)
  const back = page(title)
  return { front, back }
}

function page(title: string) {
  const doc = { lines: [] as string[] }
  fill(doc, title)
  return doc
}

function fill(doc: { lines: string[] }, line: string) {
  doc.lines.push(line)
}
