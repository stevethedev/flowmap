import type { OpenAI } from "openai";
import type { Command } from "./commands.js";

// A provider whose client comes from outside, typed (Rule 1.15); its calls go through a
// limiter the walk cannot see into, and the function handed to it still runs (Rule 1.12).
export class OpenAIProvider {
  readonly #client: OpenAI;
  readonly #limit: <T>(f: () => Promise<T>) => Promise<T>;

  constructor(client: OpenAI, limit: <T>(f: () => Promise<T>) => Promise<T>) {
    this.#client = client;
    this.#limit = limit;
  }

  async request(prompt: string): Promise<string> {
    const answer = await this.#limit(() => this.#client.responses.create({ input: prompt }));
    return answer.output_text;
  }
}

export interface Providers {
  readonly openai: OpenAIProvider;
}

// The field holds one class, made with `new`: its methods are the calls' callees.
export class ProvidersContainer implements Providers {
  readonly openai: OpenAIProvider;

  constructor(client: OpenAI, limit: <T>(f: () => Promise<T>) => Promise<T>) {
    this.openai = new OpenAIProvider(client, limit);
  }
}

export class LlmClient {
  readonly #providers: Providers;

  constructor(client: OpenAI, limit: <T>(f: () => Promise<T>) => Promise<T>) {
    this.#providers = new ProvidersContainer(client, limit);
  }

  // The command's class comes with it, through the parameter (Rule 1.11).
  async send(command: Command): Promise<string> {
    return await command.send(this.#providers);
  }
}
