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
