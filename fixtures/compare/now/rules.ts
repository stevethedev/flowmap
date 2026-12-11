export function validate(record: { title: string }) {
  if (!record.title) throw new Error('title')
  return record
}
