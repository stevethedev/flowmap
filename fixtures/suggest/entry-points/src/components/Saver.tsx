import React, { useCallback as useCb } from 'react'

// `useCallback` by the name the file imports it under, and through React's default import.
export function Saver({ save }: { save: (what: string) => void }) {
  const saveAll = useCb(() => save('all'), [save])
  const saveOne = React.useCallback(() => save('one'), [save])
  return (
    <div>
      <button onClick={saveAll}>All</button>
      <button onClick={saveOne}>One</button>
    </div>
  )
}
