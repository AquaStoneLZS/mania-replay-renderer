// AudioWorkletGlobalScope can lack the synchronous UTF-8 codecs used by
// the generated Wasm bindings. Only binding strings use these fallbacks.
if (!globalThis.TextDecoder) {
  globalThis.TextDecoder = class {
    decode(bytes = []) {
      return decodeURIComponent(Array.from(bytes, byte => '%' + byte.toString(16).padStart(2, '0')).join(''));
    }
  };
}

if (!globalThis.TextEncoder) {
  globalThis.TextEncoder = class {
    encode(text = '') {
      const escaped = encodeURIComponent(text);
      const bytes = [];
      for (let i = 0; i < escaped.length; i++) {
        if (escaped[i] === '%') {
          bytes.push(Number.parseInt(escaped.slice(i + 1, i + 3), 16));
          i += 2;
        } else {
          bytes.push(escaped.charCodeAt(i));
        }
      }
      return Uint8Array.from(bytes);
    }
  };
}
