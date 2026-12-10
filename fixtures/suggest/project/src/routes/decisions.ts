const DECISION_ROUTE = '/decisions'

// Two routes: one by the route constant in route({ url }), one by its path.
export function decisionRoutes(app: any, cache: any) {
  app.route({ url: DECISION_ROUTE, method: 'POST', handler: async (request: any) => request.body })
  app.get('/decisions/:id', async (request: any) => request.params.id)
  // Not a route: the key is not a path.
  cache.get('decisions', () => [])
}
