import { noop } from '@acme/ui'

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

// A local read from a prop is the caller's function too: not offered.
export function RowAlias({ actions }: { actions: { remove: () => void } }) {
  const remove = actions.remove
  return <button onClick={remove}>Remove</button>
}

// Nor a value that is no function the code makes: `undefined`, a package's, or a member of a local read from a prop.
export function RowOther(props: { actions: { remove: () => void } }) {
  const actions = props.actions
  return (
    <div>
      <button onClick={undefined}>None</button>
      <button onClick={noop}>Noop</button>
      <button onClick={actions.remove}>Remove</button>
    </div>
  )
}

// A function an object it makes holds: offered.
export function RowHeld() {
  const handlers = { save: () => fetch('/held-save') }
  return <button onClick={handlers.save}>Save</button>
}

// The same, the object in parentheses: offered.
export function RowParen() {
  const handlers = ({ save: () => fetch('/paren-save') })
  return <button onClick={handlers.save}>Save</button>
}
