import libheifWasmUrl from 'libheif-js/libheif-wasm/libheif.wasm?url';
import {
  applyExifOrientation,
  findEmbeddedExifOrientation,
  hasIsobmffOrientationTransform,
  validateImageDimensions,
  type DecodedRgbaImage,
} from '../image-formats';

interface LibheifChannel {
  id: number | { value?: number };
  width: number;
  height: number;
  stride: number;
  data: Uint8Array;
}

interface LibheifDecodeResult {
  code?: unknown;
  image?: unknown;
  channels?: LibheifChannel[];
}

interface LibheifModule {
  calledRun?: boolean;
  heif_init?(params: number): void;
  heif_error_code: { heif_error_Ok: unknown };
  heif_colorspace: { heif_colorspace_RGB: unknown };
  heif_chroma: { heif_chroma_interleaved_RGBA: unknown };
  heif_channel: { heif_channel_interleaved: number | { value?: number } };
  heif_context_alloc(): unknown;
  heif_context_free(ctx: unknown): void;
  heif_context_read_from_memory(
    ctx: unknown,
    data: Uint8Array,
  ): { code: unknown; message?: string };
  heif_js_context_get_primary_image_handle(ctx: unknown): unknown;
  heif_image_handle_release(handle: unknown): void;
  heif_image_handle_get_width(handle: unknown): number;
  heif_image_handle_get_height(handle: unknown): number;
  heif_js_decode_image2(
    handle: unknown,
    colorspace: unknown,
    chroma: unknown,
  ): Promise<LibheifDecodeResult> | LibheifDecodeResult;
  heif_image_release(image: unknown): void;
}

let modulePromise: Promise<LibheifModule> | undefined;

async function loadWasmBinary(): Promise<Uint8Array> {
  if (import.meta.env.VITEST && typeof window === 'undefined') {
    const { readFile } = await import('node:fs/promises');
    const { createRequire } = await import('node:module');
    const require = createRequire(import.meta.url);
    const wasmPath = require.resolve('libheif-js/libheif-wasm/libheif.wasm');
    return new Uint8Array(await readFile(wasmPath));
  }
  const response = await fetch(libheifWasmUrl, { credentials: 'same-origin' });
  if (!response.ok) throw new Error(`Failed to load HEIF decoder WASM (${response.status}).`);
  return new Uint8Array(await response.arrayBuffer());
}

async function getLibheif(): Promise<LibheifModule> {
  return (modulePromise ??= (async () => {
    const [{ default: factory }, wasmBinary] = await Promise.all([
      import('libheif-js/libheif-wasm/libheif.js'),
      loadWasmBinary(),
    ]);
    const create = factory as (options: Record<string, unknown>) => LibheifModule;
    const mod = await new Promise<LibheifModule>((resolve, reject) => {
      let settled = false;
      let ready = false;
      let instance: LibheifModule | undefined;
      const finish = () => {
        if (!settled && instance) {
          settled = true;
          resolve(instance);
        }
      };
      instance = create({
        wasmBinary,
        onRuntimeInitialized: () => {
          ready = true;
          finish();
        },
        onAbort: (reason: unknown) => {
          if (!settled) {
            settled = true;
            reject(new Error(`HEIF decoder failed: ${String(reason)}`));
          }
        },
      });
      if (ready || instance?.calledRun) finish();
    });
    mod.heif_init?.(0);
    return mod;
  })().catch((error) => {
    modulePromise = undefined;
    throw error;
  }));
}

function isInterleavedChannel(
  channelId: number | { value?: number },
  expected: number | { value?: number },
): boolean {
  if (channelId === expected) return true;
  const a = typeof channelId === 'object' && channelId ? channelId.value : channelId;
  const b = typeof expected === 'object' && expected ? expected.value : expected;
  return a !== undefined && a === b;
}

/**
 * Lazily-loaded HEIC/HEIF (and AVIF fallback) decoder using `libheif-js` WASM.
 * Validates dimensions before full pixel decode and preserves EXIF/container orientation
 * without double-rotating phone photos.
 */
export async function decodeHeif(bytes: Uint8Array): Promise<DecodedRgbaImage> {
  const heif = await getLibheif();
  const ctx = heif.heif_context_alloc();
  if (!ctx) throw new Error('Could not initialize HEIF decoder context.');
  let handle: unknown;
  let decodedImage: unknown;
  try {
    const readError = heif.heif_context_read_from_memory(ctx, bytes);
    if (readError.code !== heif.heif_error_code.heif_error_Ok) {
      throw new Error(readError.message || 'Could not parse HEIC/HEIF container.');
    }
    const primary = heif.heif_js_context_get_primary_image_handle(ctx) as
      { code?: unknown; message?: string } | undefined;
    if (!primary || (typeof primary === 'object' && 'code' in primary && primary.code)) {
      throw new Error('HEIC/HEIF file does not contain a primary image.');
    }
    handle = primary;

    const width = heif.heif_image_handle_get_width(handle);
    const height = heif.heif_image_handle_get_height(handle);
    validateImageDimensions(width, height);

    const decoded = await heif.heif_js_decode_image2(
      handle,
      heif.heif_colorspace.heif_colorspace_RGB,
      heif.heif_chroma.heif_chroma_interleaved_RGBA,
    );
    if (!decoded || decoded.code || !decoded.channels?.length) {
      throw new Error('Could not decode HEIC/HEIF image pixels.');
    }
    decodedImage = decoded.image;

    const plane = decoded.channels.find((channel) =>
      isInterleavedChannel(channel.id, heif.heif_channel.heif_channel_interleaved),
    );
    if (!plane) throw new Error('Decoded HEIC/HEIF image missing RGBA plane.');

    const outWidth = plane.width || width;
    const outHeight = plane.height || height;
    validateImageDimensions(outWidth, outHeight);

    const rgba = new Uint8ClampedArray(outWidth * outHeight * 4);
    const rowBytes = outWidth * 4;
    if (plane.stride === rowBytes) {
      rgba.set(plane.data.subarray(0, rgba.length));
    } else {
      for (let y = 0; y < outHeight; y++) {
        const srcStart = y * plane.stride;
        rgba.set(plane.data.subarray(srcStart, srcStart + rowBytes), y * rowBytes);
      }
    }

    // `libheif` applies ISO-BMFF `irot`/`imir` transforms natively. Only apply EXIF orientation
    // when the container has no `irot`/`imir` transform boxes, preventing double-rotation.
    const fallbackOrientation = hasIsobmffOrientationTransform(bytes)
      ? 1
      : findEmbeddedExifOrientation(bytes);
    const oriented = applyExifOrientation(rgba, outWidth, outHeight, fallbackOrientation);
    validateImageDimensions(oriented.width, oriented.height);
    return oriented;
  } finally {
    if (decodedImage) heif.heif_image_release(decodedImage);
    if (handle) heif.heif_image_handle_release(handle);
    heif.heif_context_free(ctx);
  }
}
