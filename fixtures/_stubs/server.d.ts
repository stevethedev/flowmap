declare module "@prisma/client" {
  export class PrismaClient {
    $executeRaw(query: TemplateStringsArray, ...values: unknown[]): Promise<number>;
    $transaction<T>(fn: (tx: PrismaClient) => Promise<T>): Promise<T>;
    slot: {
      findFirst(args: { where: { uid: string } }): Promise<{ uid: string } | null>;
      create(args: { data: { uid: string } }): Promise<{ uid: string }>;
    };
  }
}
declare module "next" {
  export interface NextApiResponse {
    setHeader(name: string, value: string): this;
  }
}
declare module "fastify" {
  export interface FastifyRequest {
    body: { id: string };
  }
  export interface FastifyReply {
    code(status: number): FastifyReply;
    send(payload: unknown): FastifyReply;
  }
  export type Handler = (request: FastifyRequest, reply: FastifyReply) => unknown;
  export interface FastifyInstance {
    withTypeProvider<T>(): FastifyInstance;
    route(options: { url: string; method: string; handler: Handler }): void;
    post(url: string, handler: Handler): void;
  }
}
