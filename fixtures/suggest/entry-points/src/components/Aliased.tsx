import { useCallback } from 'react'

function save(): Promise<Response> {
  return fetch('/save')
}

// A local bound to a function the file makes is that function (Rule 6.17), and React's
// `useCallback` of an inline function in the attribute is found by its line.
export function Aliased() {
  const onSave = save
  return (
    <div>
      <a onClick={onSave} />
      <b onClick={useCallback(() => fetch('/inline'), [])} />
    </div>
  )
}

// A local bound to that function behind a type-only wrapper is that function too.
export function AliasedCast() {
  const onSave = save as () => Promise<Response>
  return <a onClick={onSave} />
}
