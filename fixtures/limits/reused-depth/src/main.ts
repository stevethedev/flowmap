// a warms the walk below w4 near the top of the stack. b reaches the same last calls
// 59 calls deeper, where a fresh walk stops at the depth limit before save: the warmed
// walk is not given there (Rule 5.1), since what it walked below would not fit.
import { writeFile } from "node:fs/promises";
function w1(x: Doc): unknown { return w2(x); }
function w2(x: Doc): unknown { return w3(x); }
function w3(x: Doc): unknown { return w4(x); }
function w4(x: Doc): unknown { return save(x); }
type Doc = { v: string };
async function save(doc: Doc): Promise<void> { await writeFile("out", doc.v, "utf8"); }
function make(seed: string): Doc { return { v: seed }; }
function d1(x: Doc): unknown { return d2(x); }
function d2(x: Doc): unknown { return d3(x); }
function d3(x: Doc): unknown { return d4(x); }
function d4(x: Doc): unknown { return d5(x); }
function d5(x: Doc): unknown { return d6(x); }
function d6(x: Doc): unknown { return d7(x); }
function d7(x: Doc): unknown { return d8(x); }
function d8(x: Doc): unknown { return d9(x); }
function d9(x: Doc): unknown { return d10(x); }
function d10(x: Doc): unknown { return d11(x); }
function d11(x: Doc): unknown { return d12(x); }
function d12(x: Doc): unknown { return d13(x); }
function d13(x: Doc): unknown { return d14(x); }
function d14(x: Doc): unknown { return d15(x); }
function d15(x: Doc): unknown { return d16(x); }
function d16(x: Doc): unknown { return d17(x); }
function d17(x: Doc): unknown { return d18(x); }
function d18(x: Doc): unknown { return d19(x); }
function d19(x: Doc): unknown { return d20(x); }
function d20(x: Doc): unknown { return d21(x); }
function d21(x: Doc): unknown { return d22(x); }
function d22(x: Doc): unknown { return d23(x); }
function d23(x: Doc): unknown { return d24(x); }
function d24(x: Doc): unknown { return d25(x); }
function d25(x: Doc): unknown { return d26(x); }
function d26(x: Doc): unknown { return d27(x); }
function d27(x: Doc): unknown { return d28(x); }
function d28(x: Doc): unknown { return d29(x); }
function d29(x: Doc): unknown { return d30(x); }
function d30(x: Doc): unknown { return d31(x); }
function d31(x: Doc): unknown { return d32(x); }
function d32(x: Doc): unknown { return d33(x); }
function d33(x: Doc): unknown { return d34(x); }
function d34(x: Doc): unknown { return d35(x); }
function d35(x: Doc): unknown { return d36(x); }
function d36(x: Doc): unknown { return d37(x); }
function d37(x: Doc): unknown { return d38(x); }
function d38(x: Doc): unknown { return d39(x); }
function d39(x: Doc): unknown { return d40(x); }
function d40(x: Doc): unknown { return d41(x); }
function d41(x: Doc): unknown { return d42(x); }
function d42(x: Doc): unknown { return d43(x); }
function d43(x: Doc): unknown { return d44(x); }
function d44(x: Doc): unknown { return d45(x); }
function d45(x: Doc): unknown { return d46(x); }
function d46(x: Doc): unknown { return d47(x); }
function d47(x: Doc): unknown { return d48(x); }
function d48(x: Doc): unknown { return d49(x); }
function d49(x: Doc): unknown { return d50(x); }
function d50(x: Doc): unknown { return d51(x); }
function d51(x: Doc): unknown { return d52(x); }
function d52(x: Doc): unknown { return d53(x); }
function d53(x: Doc): unknown { return d54(x); }
function d54(x: Doc): unknown { return d55(x); }
function d55(x: Doc): unknown { return d56(x); }
function d56(x: Doc): unknown { return d57(x); }
function d57(x: Doc): unknown { return d58(x); }
function d58(x: Doc): unknown { return d59(x); }
function d59(x: Doc): unknown { return w1(x); }
export function main(seed: string): void {
  const a = make(seed);
  const b = make(seed);
  w1(a);
  d1(b);
}
