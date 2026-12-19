declare const schema: unknown

export function makeRouter(t: any) {
  return t.router({
    createUser: t.procedure.input(schema).mutation(async ({ input }: { input: unknown }) => input),
    users: t.procedure.query(() => []),
  })
}
