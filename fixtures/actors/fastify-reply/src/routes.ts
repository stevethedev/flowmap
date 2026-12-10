import type { FastifyInstance } from 'fastify'
import { saveDecision } from './decisions'

// The catalog knows Fastify: route() hands its handler a request and a reply, code()
// returns the reply, and send() delivers to the Client, who sent the request (Rule 6.12).
// What send() itself returns is not something the Client gets, and the reply is the way
// back, not something the Client gives.
export default function decisionRoutes(fastify: FastifyInstance): void {
  const f = fastify.withTypeProvider<unknown>()
  f.route({
    url: '/decisions',
    method: 'POST',
    handler: async (request, reply) => {
      const decision = await saveDecision(request.body.id)
      return reply.code(201).send(decision)
    },
  })
}
