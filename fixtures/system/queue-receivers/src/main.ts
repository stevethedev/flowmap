// send enqueues for each client at one call. The first walk's two clients both name alpha;
// the second call reuses that walk (Rule 5.1) with clients naming gamma and beta, and each
// job goes to its own client's queue (Rule 6.14).
function w1(x: any, y: any, f: (x: any, y: any) => any): any { return w2(x, y, f); }
function w2(x: any, y: any, f: (x: any, y: any) => any): any { return w3(x, y, f); }
function w3(x: any, y: any, f: (x: any, y: any) => any): any { return w4(x, y, f); }
function w4(x: any, y: any, f: (x: any, y: any) => any): any { return f(x, y); }
function makeQueue(seed: string): any { return { seed }; }
function send(c: any): Promise<void> { return c.enqueue('job', { id: 'x' }); }
function pushBoth(p: any, q: any): unknown[] { return [send(p), send(q)]; }
export function main(seed: string): unknown[] {
  const alphaQueue = makeQueue(seed);
  const alpha = makeQueue(seed);
  const gammaQueue = makeQueue(seed);
  const betaQueue = makeQueue(seed);
  return [w1(alphaQueue, alpha, pushBoth), w1(gammaQueue, betaQueue, pushBoth)];
}
