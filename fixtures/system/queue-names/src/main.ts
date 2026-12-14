// Two queue clients made alike, named only by the locals they were bound to: each job goes
// to its own queue, though the second send reuses the first's walk (Rule 5.1, 6.14).
function w1(x: any, f: (x: any) => any): any { return w2(x, f); }
function w2(x: any, f: (x: any) => any): any { return w3(x, f); }
function w3(x: any, f: (x: any) => any): any { return w4(x, f); }
function w4(x: any, f: (x: any) => any): any { return f(x); }
function makeQueue(seed: string): any { return { seed }; }
function push(q: any): Promise<void> { return q.enqueue('job', { id: 'x' }); }
export function main(seed: string): unknown[] {
  const alphaQueue = makeQueue(seed);
  const betaQueue = makeQueue(seed);
  return [w1(alphaQueue, push), w1(betaQueue, push)];
}
