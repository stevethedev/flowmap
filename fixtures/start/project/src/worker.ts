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
  [1].forEach((x) => save(String(x))); queue.after(async (b: string) => erase(b)); more();
}

export function shutdown(reason: string): string {
  return save(reason);
}

export function makeHandler(): (job: { id: string }) => Promise<string> {
  return async (job: { id: string }) => save(job.id);
}

// A key in a call that hands no function, whose function is made later, in a callee or in a
// template: the key still finds the function the later call with it is handed.
export function more(): void {
  makeKeyed("digest2");
  queue.process("digest2", async (job: { id: string }) => erase(job.id));
  queue.label("digest3", `${async (b: string) => save(b)}`);
  queue.process("digest3", async (job: { id: string }) => erase(job.id));
}

export function makeKeyed(key: string): (job: { id: string }) => Promise<string> {
  return async (job: { id: string }) => save(key + job.id);
}
