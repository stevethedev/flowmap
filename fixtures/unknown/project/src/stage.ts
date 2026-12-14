import type { OpenAI } from "openai";
import { kebabCase } from "lodash-es";
import * as mime from "mime-types";
import { slugify } from "slugify-lite";
import { heading } from "./format";

// Calls that leave the workspace with no catalog entry: the analyzer lists them with the
// keys a catalog entry could take, narrowest first. A global, a method of a string and a
// workspace function are not listed, nor a call the catalog dismisses.
export class SummaryStage {
  readonly #client: OpenAI;

  constructor(client: OpenAI) {
    this.#client = client;
  }

  async handle(job: { title: string; path: string }): Promise<string> {
    const answer = await this.#client.responses.create({ input: job.title });
    const id = kebabCase(job.title);
    const type = mime.lookup(job.path);
    const slug = slugify(job.title);
    const body = JSON.stringify({ id, type, slug, text: answer.output_text.trim() });
    return heading(body);
  }
}
