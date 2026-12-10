import type { PrismaClient } from "@prisma/client";

export abstract class RepositoryCommand<T> {
  abstract invoke(client: PrismaClient): Promise<T>;
}

export class Repository {
  readonly #client: PrismaClient;

  constructor(client: PrismaClient) {
    this.#client = client;
  }

  async send<T>(command: RepositoryCommand<T>): Promise<T> {
    return await command.invoke(this.#client);
  }
}

// A tagged template on a PrismaClient is a query the database answers (Rule 6.7).
export class SaveEnrichmentCommand extends RepositoryCommand<number> {
  readonly #id: string;
  readonly #patch: string;

  constructor(id: string, patch: string) {
    super();
    this.#id = id;
    this.#patch = patch;
  }

  async invoke(client: PrismaClient): Promise<number> {
    return await client.$executeRaw`UPDATE signals SET enrichment = ${this.#patch} WHERE id = ${this.#id}`;
  }
}
