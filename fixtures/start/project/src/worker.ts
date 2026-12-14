import * as queue from "bullish";
import { onSignal } from "signals-lite";
import { save } from "./store";

// Functions handed to outside calls no catalog entry covers: each can start a use case.
export function main(): void {
  queue.process("digest", async (job: { id: string }) => {
    return save(job.id);
  });
  queue.later(async (at: string) => {
    return save(at);
  });
  onSignal("SIGTERM", shutdown);
}

export function shutdown(reason: string): string {
  return save(reason);
}
