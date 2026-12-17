// A handler read from a prop is the caller's, which the walk does not run: not offered.
export function Row({ actions, onPick }: { actions: { remove: () => void }; onPick: () => void }) {
  return (
    <div>
      <button onClick={actions.remove}>Remove</button>
      <a onClick={onPick}>Pick</a>
    </div>
  )
}
