function Widget({ onClick }: { onClick: () => void }) {
  return <span onClick={onClick}>Widget</span>
}

// A component's inline handler and an element's for one event on one line: the line site runs the
// component's, which comes first, so the element's is not offered.
export function Covered() {
  return <div><Widget onClick={() => fetch('/widget')} /><button onClick={() => fetch('/button')} /></div>
}
