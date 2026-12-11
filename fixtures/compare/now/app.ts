import { persist } from './store'
import { validate } from './rules'

// Since then: the draft is validated, and persist is told who saved it.
export function save(draft: { title: string }, user: string) {
  const record = validate({ title: draft.title })
  return persist(record, user)
}
