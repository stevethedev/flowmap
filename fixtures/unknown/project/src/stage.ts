import type { OpenAI } from "openai";
import { kebabCase } from "lodash-es";
import * as mime from "mime-types";
import { slugify } from "slugify-lite";
import { client as http } from "http-sdk";
import api from "rest-api";
import { sql } from "sql-tag";
import { heading } from "./format";

// Calls that leave the workspace with no catalog entry: the analyzer lists them with the
// keys a catalog entry could take, narrowest first. A global, a method of a string and a
// workspace function are not listed, nor a call the catalog dismisses. A method of a named or
// default import and an imported template tag are listed like a namespace's function.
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
    const page = await http.fetch(job.path);
    const listed = api.get(job.path);
    const query = sql`SELECT ${job.title}`;
    const body = JSON.stringify({ id, type, slug, page, listed, query, text: answer.output_text.trim() });
    return heading(body);
  }
}
