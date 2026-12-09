// Calls the walk runs (Rule 1.12), errors (Rule 8.7), and a store write naming its value
// (Rule 2.9).
let last: string[] = []

const report = (err: unknown): string => {
  const message = String(err)
  return message
}

export function serve(method: string, ...rest: string[]): string {
  if (method === 'HEAD') {
    serve('GET', ...rest)
  }
  try {
    const out = run(rest)
    last = [out]
    return out
  } catch (err) {
    return report(err)
  } finally {
    console.log('done')
  }

  function run(parts: string[]): string {
    const handlers = [(p: string[]) => p.join('/')]
    const joined = handlers[0](parts)
    return (() => joined)()
  }
}
