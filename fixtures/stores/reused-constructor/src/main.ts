function w1(x: { v: string }, tag: string): Holder { return w2(x, tag); }
function w2(x: { v: string }, tag: string): Holder { return w3(x, tag); }
function w3(x: { v: string }, tag: string): Holder { return w4(x, tag); }
function w4(x: { v: string }, tag: string): Holder { return new Holder(x); }
class Holder {
  constructor(private doc: { v: string }) {}
  read(): { v: string } { return this.doc; }
}
function make(seed: string): { v: string } { return { v: seed }; }
export function main(seed: string): { v: string }[] {
  const a = make(seed);
  const b = make(seed);
  const ha = w1(a, "first");
  const hb = w1(b, "second");
  return [ha.read(), hb.read()];
}
