import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { drawingFor, ico } from "../make-icons.mjs";

describe("drawingFor", () => {
  it("uses the heavier small drawing at 32 px and below, where the large one's strokes close up", () => {
    assert.equal(drawingFor(16), "small");
    assert.equal(drawingFor(32), "small");
    assert.equal(drawingFor(44), "large");
    assert.equal(drawingFor(512), "large");
  });
});

describe("ico", () => {
  it("writes a header, one directory entry per image, then each PNG at the offset its entry gives", () => {
    const small = Buffer.from("small png");
    const large = Buffer.from("a larger png");
    const file = ico([
      { size: 16, png: small },
      { size: 256, png: large },
    ]);

    assert.deepEqual([file.readUInt16LE(0), file.readUInt16LE(2), file.readUInt16LE(4)], [0, 1, 2]);
    const entry = (n) => file.subarray(6 + 16 * n, 6 + 16 * (n + 1));
    assert.deepEqual([entry(0).readUInt8(0), entry(0).readUInt8(1)], [16, 16]);
    assert.deepEqual([entry(1).readUInt8(0), entry(1).readUInt8(1)], [0, 0], "256 px is written as 0");
    for (const [n, png] of [small, large].entries()) {
      const length = entry(n).readUInt32LE(8);
      const offset = entry(n).readUInt32LE(12);
      assert.equal(entry(n).readUInt16LE(6), 32);
      assert.deepEqual(file.subarray(offset, offset + length), png);
    }
    assert.equal(file.length, 6 + 32 + small.length + large.length);
  });
});
