// The renderer owns the pixels. Read the buffer after all WASM calls
// (memory.grow detaches the old buffer) and consume the view synchronously.
export function drawCpuFrame(context, session, memory) {
  const ptr = session.framePtr();
  const len = session.frameLen();
  const w = session.frameWidth();
  const h = session.frameHeight();
  const buffer = memory.buffer;
  if (ptr <= 0 || w <= 0 || h <= 0 || len !== w * h * 4 || ptr + len > buffer.byteLength) {
    throw new RangeError('Invalid CPU frame');
  }
  const { canvas } = context;
  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w;
    canvas.height = h;
  }
  const pixels = new Uint8ClampedArray(buffer, ptr, len);
  context.putImageData(new ImageData(pixels, w, h), 0, 0);
}
