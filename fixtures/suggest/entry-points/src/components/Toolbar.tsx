export function Toolbar({ save }: { save: (what: string) => void }) {
  const exportDrawing = () => save('drawing')
  return (
    <div>
      <button onClick={exportDrawing}>Export</button>
      <input onChange={(e) => save(e.target.value)} />
    </div>
  )
}
