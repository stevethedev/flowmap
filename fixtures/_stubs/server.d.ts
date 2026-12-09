declare module "@prisma/client" {
  export class PrismaClient {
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
