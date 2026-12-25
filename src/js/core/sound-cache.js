// A missing optional sound is common. Briefly remember it, but allow a
// newly installed file to be picked up without restarting the app.
const MISSING_TTL_MS = 30_000;

export function createSoundCache({
  maxBytes = 32 * 1024 * 1024,
  maxEntries = 128,
  now = () => performance.now(),
} = {}) {
  const ready = new Map();
  const pending = new Map();
  let totalBytes = 0;

  return function loadSound(key, decode) {
    const hit = ready.get(key);
    if (hit) {
      ready.delete(key);
      if (now() < hit.expiresAt) {
        ready.set(key, hit);
        return hit.promise;
      }
      // Only missing sounds expire, and they cost zero PCM bytes.
    }
    if (pending.has(key)) return pending.get(key);

    // In-flight decodes stay shared even when the ready cache is full.
    const promise = Promise.resolve().then(decode).then(buffer => {
      const bytes = buffer ? buffer.length * buffer.numberOfChannels * Float32Array.BYTES_PER_ELEMENT : 0;
      if (bytes > maxBytes) return buffer;
      const expiresAt = buffer ? Infinity : now() + MISSING_TTL_MS;
      ready.set(key, { promise, bytes, expiresAt });
      totalBytes += bytes;
      while (totalBytes > maxBytes || ready.size > maxEntries) {
        // Drop only the cache reference. Queues and live sources own theirs.
        const [oldest, entry] = ready.entries().next().value;
        ready.delete(oldest);
        totalBytes -= entry.bytes;
      }
      return buffer;
    }, () => null).finally(() => pending.delete(key));
    pending.set(key, promise);
    return promise;
  };
}
