function save(): void {
  void fetch('/twice')
}

// Two elements on different lines hand one named handler for one event: one use case, run once.
export function Twice() {
  return (
    <div>
      <button onClick={save}>Save</button>
      <button onClick={save}>Save again</button>
    </div>
  )
}
