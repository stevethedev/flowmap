import { persist } from './store'

export function save(draft: { title: string }) {
  const record = { title: draft.title }
  return persist(record)
}
