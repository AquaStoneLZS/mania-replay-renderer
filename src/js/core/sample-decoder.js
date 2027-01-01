// Keep the original bytes on the host for Web Audio fallback. Only a
// bounded batch crosses to the worker, which answers in request order.
const queue = [];
let worker = null;
let sent = 0;
let timer;
let failed = false;

function stop() {
  clearTimeout(timer);
  if (worker) {
    worker.onmessage = worker.onerror = worker.onmessageerror = null;
    worker.terminate();
  }
  worker = null;
  sent = 0;
}

export function resetSampleDecoder() {
  stop();
  failed = false;
  // Cached skin sounds may still be needed in the next scene.
  for (const job of queue.splice(0)) job.resolve(job.cached ? undefined : null);
}

function fail() {
  stop();
  failed = true;
  for (const job of queue.splice(0)) job.resolve(undefined);
}

function pump() {
  clearTimeout(timer);
  if (!queue.length) {
    timer = setTimeout(stop, 3000);
    return;
  }
  try {
    while (sent < Math.min(queue.length, 8)) {
      const { bytes, rate, module } = queue[sent++];
      const first = !worker;
      if (first) {
        worker = new Worker(new URL('./wav-worker.js', import.meta.url), { type: 'module' });
        worker.onerror = worker.onmessageerror = fail;
        worker.onmessage = ({ data }) => {
          sent--;
          queue.shift().resolve(data ?? undefined);
          pump();
        };
      }
      worker.postMessage({ bytes, rate, module: first ? module : undefined });
    }
    timer = setTimeout(fail, 10000);
  } catch {
    fail();
  }
}

function isWav(bytes) {
  if (bytes.length < 12) return false;
  const header = new DataView(bytes.buffer, bytes.byteOffset);
  return header.getUint32(0) === 0x52494646 && header.getUint32(8) === 0x57415645;
}

export async function decodeSample(ctx, bytes, module, cached = false) {
  if (module && !failed && isWav(bytes)) {
    const planes = await new Promise(resolve => {
      queue.push({ bytes, rate: ctx.sampleRate, module, cached, resolve });
      if (sent < 8) pump();
    });
    if (planes === null) return null;
    if (planes?.length) {
      const buffer = ctx.createBuffer(planes.length, planes[0].length, ctx.sampleRate);
      planes.forEach((samples, i) => buffer.copyToChannel(samples, i));
      return buffer;
    }
  }
  return ctx.decodeAudioData(bytes.buffer);
}
