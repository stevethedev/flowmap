import { split } from './split'

// Literals are named by their source text (Rule 2.4); quotes and braces the trace format
// uses are written as ' and parentheses, so the line still parses.
export function onImport(text: string) {
  const rows = split(text, /[",\r\n]/u, '{none}')
  return rows
}
