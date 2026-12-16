function save(data?: unknown): Promise<Response> {
  return fetch('/save', { body: String(data) })
}

// A prop the catalog names (`props = "action"`), and a named handler in parentheses.
export function Form() {
  return (
    <form action={async (data) => save(data)}>
      <button onClick={(save)}>Save</button>
    </form>
  )
}
