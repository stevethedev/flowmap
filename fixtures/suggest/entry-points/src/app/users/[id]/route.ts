export async function GET(request: Request): Promise<Response> {
  return Response.json({ url: request.url })
}

export async function POST(request: Request): Promise<Response> {
  return Response.json(await request.json())
}

// Not a method name: not a route.
export function helper(): void {}
