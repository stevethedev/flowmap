import * as queue from "bullish";
import { onSignal } from "signals-lite";
import { erase, save } from "./store";

// Functions handed to outside calls no catalog entry covers: each can start a use case.
export function main(): void {
  queue.process("digest", async (job: { id: string }) => {
    return save(job.id);
  });
  queue.later(async (at: string) => {
    return save(at);
  });
  onSignal("SIGTERM", shutdown);
  queue.on("opened", async (a: string) => save(a)); queue.once("closed", async (b: string) => erase(b));
  const cb = makeHandler();
  queue.consume("mail", cb);
  queue.retry(
    "audit",
    async (a: string) => save(a),
    async (b: string) => erase(b),
  );
  queue.both("pair", async (a: string) => save(a), async (b: string) => erase(b));
  queue.process("digest", async (job: { id: string }) => erase(job.id));
  queue.later(async (a: string) => save(a)); queue.after(async (b: string) => erase(b));
  queue.consume("mail", async (b: string) => erase(b));
  queue.process("audit", async (a: string) => save(a));
  queue.process("ping", async (a: string) => save(a)); queue.later(async (b: string) => erase(b));
  [1].forEach((x) => save(String(x))); queue.after(async (b: string) => erase(b));
}

export function shutdown(reason: string): string {
  return save(reason);
}

export function makeHandler(): (job: { id: string }) => Promise<string> {
  return async (job: { id: string }) => save(job.id);
}
