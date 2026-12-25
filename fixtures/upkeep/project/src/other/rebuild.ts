import * as queue from "bullish";

export function start(): void {
  queue.process("rebuild", async (job: { id: string }) => {
    return job.id;
  });
}
