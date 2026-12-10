import { label } from './format'

export function onSave(title: string, body: string) {
  const heading = label(title)
  const text = label(body)
  return { heading, text }
}
