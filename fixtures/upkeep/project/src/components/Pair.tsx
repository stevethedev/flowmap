// Two components in one file: Opener makes `open`, Closer is handed one by whoever renders it.
// A DOM event's handler is named in its own component (or the file's top level), so Closer's
// `open` finds nothing for the walk to run.
export function Opener() {
  const open = () => "opened";
  return <button onClick={open}>Open</button>;
}

export function Closer({ open }: { open: () => string }) {
  return <button onClick={open}>Close</button>;
}
