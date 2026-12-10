import type { Providers } from "./client.js";

export abstract class Command {
  abstract send(providers: Providers): Promise<string>;
}

export class SummarizeCommand extends Command {
  readonly #prompt: string;

  constructor(text: string) {
    super();
    this.#prompt = `Summarize: ${text}`;
  }

  // A destructured parameter keeps the class of the field it names.
  async send({ openai }: Providers): Promise<string> {
    return await openai.request(this.#prompt);
  }
}

export class TopicsCommand extends Command {
  readonly #prompt: string;

  constructor(text: string) {
    super();
    this.#prompt = `Topics: ${text}`;
  }

  async send(providers: Providers): Promise<string> {
    return await providers.openai.request(this.#prompt);
  }
}
