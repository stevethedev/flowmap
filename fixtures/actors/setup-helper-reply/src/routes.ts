import { readFile } from 'node:fs/promises'

interface Router {
  route(options: { url: string; handler: (request: { body: { id: string } }) => Promise<unknown> }): void
}

async function loadTemplate() {
  const template = await readFile('template.txt', 'utf8')
  return template
}

// A helper of the setup reads the template before the route is set up; the handler uses what it read.
// The read is the setup's, not the use case's, and what it got back is the helper's input (Rule 6.10).
export async function noteRoutes(app: Router): Promise<void> {
  const template = await loadTemplate()
  app.route({
    url: '/notes',
    handler: async (request) => {
      const note = template + request.body.id
      return { note }
    },
  })
}
