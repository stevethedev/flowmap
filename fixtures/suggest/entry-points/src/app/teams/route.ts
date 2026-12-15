function handle(): Response {
  return Response.json({})
}

// One function under two method names: two routes.
export { handle as GET, handle as POST }
