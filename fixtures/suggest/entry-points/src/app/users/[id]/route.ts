export async function GET(request: Request): Promise<Response> {
  return Response.json({ url: request.url })
}

export async function POST(request: Request): Promise<Response> {
  return Response.json(await request.json())
}

// Not a method name: not a route.
export function helper(): void {}

// A method name the file does not export: not a route.
async function PUT(request: Request): Promise<Response> {
  return Response.json(await request.json())
}

// Exported under a method name: a route, its entry the function.
async function remove(request: Request): Promise<Response> {
  return Response.json({ url: request.url, put: PUT.name })
}

export { remove as DELETE }
