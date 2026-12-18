import jxlWasmUrl from '@jsquash/jxl/codec/dec/jxl_dec.wasm?url';
import decodeJxl, { init as initJxl } from '@jsquash/jxl/decode';
import { validateImageDimensions, type DecodedRgbaImage } from '../image-formats';

let initPromise: Promise<unknown> | undefined;

async function ensureJxlInitialized(): Promise<void> {
  if (!initPromise) {
    initPromise = (async () => {
      if (import.meta.env.VITEST && typeof window === 'undefined') {
        const { readFile } = await import('node:fs/promises');
        const { createRequire } = await import('node:module');
        const require = createRequire(import.meta.url);
        const wasmPath = require.resolve('@jsquash/jxl/codec/dec/jxl_dec.wasm');
        const wasmModule = await WebAssembly.compile(await readFile(wasmPath));
        return initJxl(wasmModule);
      }
      const response = await fetch(jxlWasmUrl, { credentials: 'same-origin' });
      if (!response.ok) throw new Error(`Failed to load JXL decoder WASM (${response.status}).`);
      const wasmModule = await WebAssembly.compile(await response.arrayBuffer());
      return initJxl(wasmModule);
    })().catch((error) => {
      initPromise = undefined;
      throw error;
    });
  }
  await initPromise;
}

/**
 * Lazily-loaded JPEG XL decoder using `@jsquash/jxl` (`libjxl` single-threaded WASM).
 * `libjxl` natively applies JXL orientation metadata when decoding to RGBA8 `ImageData`.
 */
export async function decodeJxlImage(bytes: Uint8Array): Promise<DecodedRgbaImage> {
  await ensureJxlInitialized();
  const buffer = bytes.buffer.slice(
    bytes.byteOffset,
    bytes.byteOffset + bytes.byteLength,
  ) as ArrayBuffer;
  const imageData = await decodeJxl(buffer);
  if (!imageData || !imageData.width || !imageData.height) {
    throw new Error('Could not decode JPEG XL image.');
  }
  validateImageDimensions(imageData.width, imageData.height);
  return {
    data: new Uint8ClampedArray(imageData.data),
    width: imageData.width,
    height: imageData.height,
  };
}
