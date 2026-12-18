function save(): Promise<Response> {
  return fetch('/save')
}

// A named and an inline handler for one event on one line: the line site is the inline one's.
export function Mixed() {
  return <div><a onClick={save} /><b onClick={() => fetch('/inline')} /></div>
}
