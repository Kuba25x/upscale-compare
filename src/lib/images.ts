import {
  MAX_FILE_BYTES,
  emptyImageMetadata,
  type LocalImage,
  type SupportedImageMime,
} from '../../shared/model';
import {
  attachEmbeddedSessionMetadata,
  embeddedToImageMetadata,
  embeddedToSessionMetadata,
  extractEmbeddedMetadataFromBytes,
  supportsEmbeddedMetadata,
  type EmbeddedImageMetadata,
} from './embedded-metadata';
import {
  detectImageMimeFromBytes,
  isNativeFirstFormat,
  normalizeDeclaredMime,
  rgbaToLosslessPngBlob,
  validateImageDimensions,
  type DecodedRgbaImage,
} from './image-formats';

export const formatBytes = (bytes: number) => `${(bytes / 1024 / 1024).toFixed(1)} MB`;

const UNSUPPORTED_FORMAT_ERROR =
  'Choose PNG, JPEG, WebP, AVIF, BMP, TIFF, HEIC, HEIF, or JXL images. PNG is recommended for lossless comparisons.';

/**
 * Dynamically imports only the requested format decoder so PNG/JPEG/WebP startup
 * incurs zero extra JS or WASM download/parse cost.
 */
export async function decodeNonNativeBytes(
  bytes: Uint8Array,
  mime: SupportedImageMime,
): Promise<DecodedRgbaImage> {
  if (mime === 'image/tiff') {
    const { decodeTiff } = await import('./decoders/tiff');
    return decodeTiff(bytes);
  }
  if (mime === 'image/heic' || mime === 'image/heif' || mime === 'image/avif') {
    const { decodeHeif } = await import('./decoders/heif');
    return decodeHeif(bytes);
  }
  if (mime === 'image/jxl') {
    const { decodeJxlImage } = await import('./decoders/jxl');
    return decodeJxlImage(bytes);
  }
  throw new Error(UNSUPPORTED_FORMAT_ERROR);
}

async function decodeNativeUrl(url: string): Promise<{ width: number; height: number }> {
  const image = new Image();
  image.src = url;
  await image.decode();
  return { width: image.naturalWidth, height: image.naturalHeight };
}

let cachedNativeAvifSupport: Promise<boolean> | undefined;

// Minimal valid 1x1 AVIF image used to detect native browser/WebView AVIF decoding once per session.
const TINY_AVIF_DATA_URL =
  'data:image/avif;base64,AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAADybWV0YQAAAAAAAAAoaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAGxpYmF2aWYAAAAADnBpdG0AAAAAAAEAAAAeaWxvYwAAAABEAAABAAEAAAABAAABGgAAAB0AAAAoaWluZgAAAAAAAQAAABppbmZlAgAAAAABAABhdjAxQ29sb3IAAAAAamlwcnAAAABLaXBjbwAAABRpc3BlAAAAAAAAAAEAAAABAAAAEHBpeGkAAAAAAwgICAAAAAxhdjFDgQ0MAAAAABNjb2xybmNseAABAA0ABoAAAAAXaXBtYQAAAAAAAAABAAEEAQKDBAAAACVtZGF0EgAKCBgANogQEAwgMg8f8D///8WfhwB8+ErK42A=';

export function supportsNativeAvif(): Promise<boolean> {
  if (typeof Image === 'undefined') return Promise.resolve(false);
  return (cachedNativeAvifSupport ??= decodeNativeUrl(TINY_AVIF_DATA_URL)
    .then(({ width, height }) => width === 1 && height === 1)
    .catch(() => false));
}

/**
 * Produces a displayable Object URL (`blob:`) for a local original file without mutating its bytes.
 * Native formats (`PNG`, `JPEG`, `WebP`, `BMP`, and native `AVIF`) reuse the original Blob directly;
 * non-native formats (`TIFF`, `HEIC`, `HEIF`, `JXL`, or `AVIF` fallback) are lazily decoded to a
 * lossless PNG display Blob while original bytes remain untouched in `file`.
 */
export async function createDisplayUrlForFile(
  file: Blob,
  mime: SupportedImageMime,
): Promise<{ url: string; width: number; height: number }> {
  if (isNativeFirstFormat(mime)) {
    const nativeUrl = URL.createObjectURL(file);
    try {
      const { width, height } = await decodeNativeUrl(nativeUrl);
      validateImageDimensions(width, height);
      return { url: nativeUrl, width, height };
    } catch (error) {
      URL.revokeObjectURL(nativeUrl);
      if (error instanceof Error && error.message.startsWith('Images must')) throw error;
      if (mime !== 'image/avif') throw error;
    }
  }

  const bytes = new Uint8Array(await file.arrayBuffer());
  const decoded = await decodeNonNativeBytes(bytes, mime);
  validateImageDimensions(decoded.width, decoded.height);
  const pngBlob = await rgbaToLosslessPngBlob(decoded);
  const displayUrl = URL.createObjectURL(pngBlob);
  return { url: displayUrl, width: decoded.width, height: decoded.height };
}

/**
 * Creates a lossless display Blob URL from raw bytes fetched from a Capacitor native file URL.
 * Used on Android WebView for formats not natively rendered by Chromium `<img>`.
 */
export async function createDisplayUrlFromRemoteBytes(
  url: string,
  mime: SupportedImageMime,
): Promise<{ url: string; width: number; height: number }> {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Could not read stored image (${response.status}).`);
  const bytes = new Uint8Array(await response.arrayBuffer());
  const decoded = await decodeNonNativeBytes(bytes, mime);
  validateImageDimensions(decoded.width, decoded.height);
  const pngBlob = await rgbaToLosslessPngBlob(decoded);
  return { url: URL.createObjectURL(pngBlob), width: decoded.width, height: decoded.height };
}

async function tryExtractEmbeddedMetadataFromBlob(
  file: Blob,
  mime: SupportedImageMime,
): Promise<EmbeddedImageMetadata | null> {
  if (!supportsEmbeddedMetadata(mime)) return null;
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    return extractEmbeddedMetadataFromBytes(mime, bytes);
  } catch {
    return null;
  }
}

export async function loadImage(file: File): Promise<LocalImage> {
  if (file.size > MAX_FILE_BYTES) throw new Error(`${file.name}: the maximum file size is 20 MB.`);
  const header = new Uint8Array(await file.slice(0, 64).arrayBuffer());
  const sniffed = detectImageMimeFromBytes(header);
  const declared = normalizeDeclaredMime(file.type, file.name);
  if (!sniffed) {
    if (declared) throw new Error(`${file.name} could not be decoded.`);
    throw new Error(UNSUPPORTED_FORMAT_ERROR);
  }
  const mime = sniffed;

  let displayUrl: string | undefined;
  try {
    const [result, embedded] = await Promise.all([
      createDisplayUrlForFile(file, mime),
      tryExtractEmbeddedMetadataFromBlob(file, mime),
    ]);
    displayUrl = result.url;
    const defaultLabel = file.name.replace(/\.[^.]+$/, '').slice(0, 120) || 'Screenshot';
    const loaded: LocalImage = {
      id: Array.from(crypto.getRandomValues(new Uint32Array(4))).join('-'),
      url: result.url,
      file,
      name: file.name,
      label: embedded?.label || defaultLabel,
      width: result.width,
      height: result.height,
      size: file.size,
      type: mime,
      metadata: embedded ? embeddedToImageMetadata(embedded) : emptyImageMetadata(),
    };
    if (embedded) {
      attachEmbeddedSessionMetadata(loaded, embeddedToSessionMetadata(embedded));
    }
    return loaded;
  } catch (error) {
    if (displayUrl) URL.revokeObjectURL(displayUrl);
    throw error instanceof Error &&
      (error.message.startsWith('Images must') || error.message.startsWith('Choose '))
      ? error
      : new Error(`${file.name} could not be decoded as a supported image.`);
  }
}
