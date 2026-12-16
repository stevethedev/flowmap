import { loose, strict } from './path'

// Both paths decode the same url at the same place, through the same last three calls: one
// datum, not two (Rule 5.1).
export function onRequest(url: string) {
  const relaxed = loose(url)
  const exact = strict(url)
  return { relaxed, exact }
}
