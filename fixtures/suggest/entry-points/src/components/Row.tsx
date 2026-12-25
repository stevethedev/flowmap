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
import { Component, useCallback } from 'react'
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

// A function an expression-bodied arrow would assign data to, were it called: still the handler.
export function RowResetLater() {
  let save = () => fetch('/reset-save')
  const reset = () => (save = null as never)
  void reset
  return <button onClick={save}>Save</button>
}

// The same for a function an object it makes holds.
export function RowHeldReset() {
  let handlers = { save: () => fetch('/held-reset-save') }
  const reset = () => (handlers = null as never)
  void reset
  return <button onClick={handlers.save}>Save</button>
}

let moduleSave = () => fetch('/module-save')
moduleSave = null as never

// Nor a module-level name assigned what is no function: the walk reads it as that value.
export function RowModuleSave() {
  return <button onClick={moduleSave}>Save</button>
}

let topLetSave = () => fetch('/top-let-save')

// Nor a module-level `let`, which the walk reads as a store, not a function it runs.
export function RowTopLet() {
  return <button onClick={topLetSave}>Save</button>
}

// A block's function hides the component's parameter of its name: offered. A nested function's parameter of that name
// inside the block is the caller's again (the `map` callback's, on blur): not offered.
export function RowBlockShadowsParam(save: unknown) {
  void save
  {
    const save = () => fetch('/block-shadow-save')
    return (
      <div>
        <button onClick={save}>Save</button>
        {[save].map((save) => (
          <a key="pick" onBlur={save}>
            Pick
          </a>
        ))}
      </div>
    )
  }
}

// A local a plain `=` assigns a function after it is declared: offered.
export function RowLetAssigned() {
  let save
  save = () => fetch('/let-assigned-save')
  return <button onClick={save}>Save</button>
}

// A block's `let` a plain `=` directly in the block assigns a function: offered.
export function RowBlockLetAssigned(ready: boolean) {
  if (ready) {
    let save
    save = () => fetch('/block-let-assigned-save')
    return <button onClick={save}>Save</button>
  }
  return null
}

// A class it only declares does not run its fields: one that assigns the handler leaves it a function. Offered.
export function RowClassField() {
  let save = () => fetch('/class-field-save')
  class Reset {
    field = (save = null as never)
  }
  void Reset
  return <button onClick={save}>Save</button>
}

// The same for an object holding the handler.
export function RowHeldClassField() {
  let handlers = { save: () => fetch('/held-class-field-save') }
  class Reset {
    field = (handlers = null as never)
  }
  void Reset
  return <button onClick={handlers.save}>Save</button>
}

// A handler behind a type-only wrapper is the function it wraps, as the walk reads it: offered.
export function RowWrapped() {
  const save = (() => fetch('/wrapped-save')) as () => Promise<Response>
  return <button onClick={save}>Save</button>
}

// A holder behind a type-only wrapper is the object it wraps.
export function RowHeldWrapped() {
  const handlers = { save: () => fetch('/held-wrapped-save') } as { save: () => Promise<Response> }
  return <button onClick={handlers.save}>Save</button>
}

// A named handler behind a type-only wrapper runs by its line, as the walk finds it.
export function RowNamedWrapped() {
  const save = () => fetch('/named-wrapped')
  return <button onClick={save as () => void}>Save</button>
}

// A block's own `useCallback` hides React's for the block's functions: `save` is null, not offered.
export function RowBlockHook() {
  {
    const useCallback = (f: () => unknown) => (f ? null : null)
    const save = useCallback(() => fetch('/block-hook'))
    return <button onClick={save}>Save</button>
  }
}

// React's, outside such a block, still keeps its function: offered.
export function RowKeptHook() {
  const save = useCallback(() => fetch('/kept-hook'), [])
  return <button onClick={save}>Save</button>
}

// A nested function's parameter default assigns only when that function is called: `save` is still the handler.
export function RowDefaultReset() {
  let save = () => fetch('/default-reset-save')
  function reset(x = (save = null as unknown as () => Promise<Response>)): void {
    void x
  }
  void reset
  return <button onClick={save}>Save</button>
}

// So is a held one's.
export function RowHeldDefaultReset(props: { other: { save: () => Promise<Response> } }) {
  let handlers = { save: () => fetch('/held-default-reset-save') }
  function reset(x = (handlers = props.other)): void {
    void x
  }
  void reset
  return <button onClick={handlers.save}>Save</button>
}

// A kept function the hook is handed by name is that function, as the walk returns it.
import { useCallback } from 'react'

export function RowNamedHook() {
  const save = () => fetch('/named-hook-save')
  const stable = useCallback(save, [])
  return <button onClick={stable}>Save</button>
}

// A prop handed a name before it has its function gets nothing, as in the walk.
export function RowBeforeValue() {
  let save: (() => void) | undefined
  const button = <button onClick={save}>Save</button>
  save = () => {
    void fetch('/before-value')
  }
  return button
}
