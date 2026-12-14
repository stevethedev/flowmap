// `onActivate` is a prop: the function is made by whoever renders Row, so Row's click is not
// a use case of its own (the caller's is, through its callback prop, Rule 7).
export function Row({ onActivate, actions }: { onActivate: () => void; actions: { open: () => void } }) {
  const handlers = { remove: () => actions.open() }
  return (
    <div>
      <button onClick={onActivate}>Go</button>
      <button onClick={actions.open}>Open</button>
      <button onClick={handlers.remove}>Remove</button>
    </div>
  )
}
