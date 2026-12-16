// page runs twice, from two calls, and makes a doc each time. Its call to fill goes through
// the same three calls both times, given a doc made at the same place from the same title,
// so the second reuses the first's walk (Rule 5.1). The update must still land on the
// second doc.
export function onPrint(title: string) {
  const front = page(title)
  const back = page(title)
  return { front, back }
}

function page(title: string) {
  const doc = { lines: [] as string[] }
  write(doc, title)
  return doc
}

function write(doc: { lines: string[] }, line: string) {
  layout(doc, line)
}

function layout(doc: { lines: string[] }, line: string) {
  fill(doc, line)
}

function fill(doc: { lines: string[] }, line: string) {
  doc.lines.push(line)
}
