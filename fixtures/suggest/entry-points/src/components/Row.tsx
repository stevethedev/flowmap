import { noop } from '@acme/ui'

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
