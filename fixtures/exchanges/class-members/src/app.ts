import { Ctx } from './ctx'

export function respond(status: number, body: string) {
  const c = new Ctx(status)
  c.res = c.text(body)
  return c.res
}
