// Two inline handlers for one event on one line share its line site: only the first is offered.
export function Pair() {
  return <div><a onClick={() => fetch('/x')} /><b onClick={() => fetch('/y')} /></div>
}
