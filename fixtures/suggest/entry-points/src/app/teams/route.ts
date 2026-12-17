function handle(): Response {
  return Response.json({})
}

// One function under two method names: one route, titled by both.
export { handle as GET, handle as POST }

// Type-only exports are no routes.
export type { handle as PUT }
export { type handle as PATCH }
