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

// Imported here, below the components above, so their lines stay where tests cite them.
import { Component } from 'react'
import * as imported from './handlers'

// Not a class's method or prop (`this.save`, `this.props.onSave`): the walk does not read a method as a value.
export class RowClass extends Component<{ onSave: () => void }> {
  save = () => fetch('/class-save')
  render() {
    return (
      <div>
        <button onClick={this.save}>Save</button>
        <button onClick={this.props.onSave}>Save</button>
      </div>
    )
  }
}

const toolbar = { save: () => fetch('/top-save') }

// Nor a member of an import or of an object made at the top level: the walk reads it as a value it does not know.
export function RowImported() {
  return (
    <div>
      <button onClick={imported.save}>Save</button>
      <button onClick={toolbar.save}>Save</button>
    </div>
  )
}

// Nor a held path whose name a block binds to data: the block's `handlers` is the caller's.
export function RowShadowed(props: { actions: { save: () => void } }) {
  const handlers = { save: () => fetch('/outer-save') }
  void handlers
  {
    const handlers = props.actions
    return <button onClick={handlers.save}>Save</button>
  }
}

// Nor one a destructuring assignment binds to data (`({ handlers } = props)`).
export function RowAssigned(props: { handlers: { save: () => Promise<Response> } }) {
  let handlers = { save: () => fetch('/assigned-save') }
  ;({ handlers } = props)
  return <button onClick={handlers.save}>Save</button>
}

class Controller {
  focus(): void {}
}

// Nor a class's method by its bare name: `focus` names no function the walk reads.
export function RowMethod() {
  void Controller
  return <button onClick={focus}>Focus</button>
}

// Nor a local assigned the caller's function: the walk reads it as a prop's.
export function RowReassigned(props: { onSave: () => void }) {
  let save = () => fetch('/reassigned-save')
  save = props.onSave
  return <button onClick={save}>Save</button>
}
