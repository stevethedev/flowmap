// `open` is made in Opener: Closer is handed its own `open` as a prop, so Closer's click is not
// a use case of its own (Rule 6.15: a name made in the same component or at the top level).
export function Opener() {
  const open = () => undefined
  return <button onClick={open}>Open</button>
}

export function Closer({ open }: { open: () => void }) {
  return <button onClick={open}>Close</button>
}
