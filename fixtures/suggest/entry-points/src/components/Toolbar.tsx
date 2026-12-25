function save(): void {}

export function Toolbar({ save: saveAs }: { save: (what: string) => void }) {
  const exportDrawing = () => saveAs('drawing')
  return (
    <div>
      <button onClick={exportDrawing}>Export</button>
      <input onChange={(e) => saveAs(e.target.value)} />
    </div>
  )
}

// A handler made at the module's top level.
export function SaveButton() {
  return (
    <div>
      <button onClick={save}>Save</button>
      <input onChange={save} onBlur={save} />
    </div>
  )
}
