import { type LlmClient, SummarizeCommand, TopicsCommand } from "@acme/llm";
import { type Repository, SaveEnrichmentCommand } from "@acme/repo";

// The clients are given to the constructor, so only their written types say which
// classes they are (Rule 1.15); the packages resolve by name to their sources (Rule 1.14).
export class EnrichmentStage {
  readonly #llm: LlmClient;
  readonly #repository: Repository;

  constructor(llm: LlmClient, repository: Repository) {
    this.#llm = llm;
    this.#repository = repository;
  }

  async handle(job: { id: string; text: string }): Promise<{ summary: string; topics: string }> {
    // Each element of `Promise.all` keeps its own value through the destructuring.
    const [summary, topics] = await Promise.all([
      this.#llm.send(new SummarizeCommand(job.text)),
      this.#llm.send(new TopicsCommand(job.text)),
    ]);
    await this.#repository.send(new SaveEnrichmentCommand(job.id, summary + topics));
    return { summary, topics };
  }
}
