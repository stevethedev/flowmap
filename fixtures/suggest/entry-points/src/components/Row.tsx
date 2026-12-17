// A handler read from a prop is the caller's, which the walk does not run: not offered.
export function Row({ actions, onPick }: { actions: { remove: () => void }; onPick: () => void }) {
  return (
    <div>
      <button onClick={actions.remove}>Remove</button>
      <a onClick={onPick}>Pick</a>
    </div>
  )
}

// A local read from a prop is the caller's function too: not offered.
export function RowAlias({ actions }: { actions: { remove: () => void } }) {
  const remove = actions.remove
  return <button onClick={remove}>Remove</button>
}
