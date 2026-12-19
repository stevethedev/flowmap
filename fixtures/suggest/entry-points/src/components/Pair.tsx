// Two inline handlers for one event on one line share its line site: only the first is offered.
export function Pair() {
  return <div><a onClick={() => fetch('/x')} /><b onClick={() => fetch('/y')} /></div>
}

// `open` is made in Opener: Closer is handed its own `open` as a prop, so Closer's click is not
// a use case of its own (Rule 6.15: a name made in the same component or at the top level).
export function Opener() {
  const open = () => undefined
  return <button onClick={open}>Open</button>
}

export function Closer({ open }: { open: () => void }) {
  return <button onClick={open}>Close</button>
}
