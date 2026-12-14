import * as queue from "bullish";

export function main(): void {
  queue.process("digest", async (job: { id: string }) => {
    return job.id;
  });
  queue.later(async (at: string) => {
    return at;
  });
}
