import { saveDecision } from './decisions'

interface Router {
  route(options: { url: string; handler: (request: { body: { id: string } }) => Promise<unknown> }): void
}

// The handler is handed to the router, which calls it for each request. The entry names
// it by its line, so it is the use case: the Client gives the request and gets what it
// returns (Rule 6.10). Setting up the route is not part of it.
export function decisionRoutes(app: Router): void {
  const prefix = '/decisions'
  app.route({
    url: prefix,
    handler: async (request) => {
      const decision = await saveDecision(request.body.id)
      return { decision }
    },
  })
}
