import assert from 'node:assert/strict';
import test from 'node:test';
import { drawCpuFrame } from '../../src/js/core/cpu-frame.js';

globalThis.ImageData = class {
  constructor(data, width, height) { Object.assign(this, { data, width, height }); }
};

function frame(ptr, w, h, len = w * h * 4) {
  return {
    framePtr: () => ptr, frameLen: () => len,
    frameWidth: () => w, frameHeight: () => h,
  };
}

test('CPU canvas reads the first RGBA byte and refreshes the view after growth and session changes', () => {
  const memory = new WebAssembly.Memory({ initial: 1 });
  const session = frame(64, 2, 1);
  const canvas = {};
  let drawn;
  const context = {
    canvas,
    putImageData(image, x, y) {
      assert.deepEqual([x, y], [0, 0]);
      assert.deepEqual([canvas.width, canvas.height], [image.width, image.height]);
      assert.ok(image.data instanceof Uint8ClampedArray);
      assert.equal(image.data.buffer, memory.buffer);
      drawn = image.data;
    },
  };
  const pixels = [255, 255, 255, 255, 10, 20, 30, 255];
  new Uint8Array(memory.buffer, 64, 8).set(pixels);
  drawCpuFrame(context, session, memory);
  assert.deepEqual([...drawn], pixels);

  const previous = drawn;
  session.frameHeight = () => {
    memory.grow(1);
    new Uint8Array(memory.buffer)[64] = 42;
    return 1;
  };
  drawCpuFrame(context, session, memory);
  assert.equal(previous.byteLength, 0);
  assert.equal(drawn[0], 42);

  const ptr = memory.buffer.byteLength - 8;
  drawCpuFrame(context, frame(ptr, 1, 2), memory);
  assert.equal(drawn.byteOffset, ptr);
  assert.deepEqual(canvas, { width: 1, height: 2 });
});

test('invalid CPU frames are rejected before resizing or drawing', () => {
  const memory = new WebAssembly.Memory({ initial: 1 });
  const context = { canvas: {}, putImageData: () => assert.fail('invalid frame drawn') };
  for (const invalid of [
    frame(0, 1, 1), frame(8, 0, 1), frame(8, 1, 0),
    frame(8, 1, 1, 16), frame(memory.buffer.byteLength - 3, 1, 1),
  ]) {
    assert.throws(() => drawCpuFrame(context, invalid, memory), /Invalid CPU frame/);
  }
  assert.deepEqual(context.canvas, {});
});
