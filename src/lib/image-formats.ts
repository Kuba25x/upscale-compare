import {
  MAX_DIMENSION,
  MAX_PIXELS,
  SUPPORTED_IMAGE_MIME_TYPES,
  type SupportedImageMime,
} from '../../shared/model';

export type DecodedRgbaImage = {
  data: Uint8ClampedArray;
  width: number;
  height: number;
};

export const SUPPORTED_FORMATS_LIST = 'PNG, JPEG, WebP, AVIF, BMP, TIFF, HEIC, HEIF, JXL';

export const FILE_INPUT_ACCEPT = [
  ...SUPPORTED_IMAGE_MIME_TYPES,
  'image/x-ms-bmp',
  '.png',
  '.jpg',
  '.jpeg',
  '.webp',
  '.avif',
  '.bmp',
  '.tif',
  '.tiff',
  '.heic',
  '.heif',
  '.hif',
  '.jxl',
].join(',');

const MIME_ALIASES: Record<string, SupportedImageMime> = {
  'image/png': 'image/png',
  'image/jpeg': 'image/jpeg',
  'image/jpg': 'image/jpeg',
  'image/webp': 'image/webp',
  'image/avif': 'image/avif',
  'image/bmp': 'image/bmp',
  'image/x-ms-bmp': 'image/bmp',
  'image/x-bmp': 'image/bmp',
  'image/tiff': 'image/tiff',
  'image/x-tiff': 'image/tiff',
  'image/heic': 'image/heic',
  'image/heic-sequence': 'image/heic',
  'image/heif': 'image/heif',
  'image/heif-sequence': 'image/heif',
  'image/jxl': 'image/jxl',
};

const EXT_TO_MIME: Record<string, SupportedImageMime> = {
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.avif': 'image/avif',
  '.bmp': 'image/bmp',
  '.tif': 'image/tiff',
  '.tiff': 'image/tiff',
  '.heic': 'image/heic',
  '.heif': 'image/heif',
  '.hif': 'image/heif',
  '.jxl': 'image/jxl',
};

const VALID_BMP_DIB_SIZES = new Set([12, 40, 52, 56, 64, 108, 124]);

export function normalizeDeclaredMime(
  mime: string | undefined,
  fileName?: string,
): SupportedImageMime | null {
  const cleaned = mime?.split(';')[0]?.trim().toLowerCase() ?? '';
  if (cleaned && cleaned in MIME_ALIASES) return MIME_ALIASES[cleaned];
  if (fileName) {
    const match = fileName.toLowerCase().match(/\.[^.]+$/);
    if (match && match[0] in EXT_TO_MIME) return EXT_TO_MIME[match[0]];
  }
  return null;
}

function readAscii(bytes: Uint8Array, offset: number, length: number): string {
  let out = '';
  for (let i = 0; i < length; i++) out += String.fromCharCode(bytes[offset + i]);
  return out;
}

function readU32BE(bytes: Uint8Array, offset: number): number {
  return (
    ((bytes[offset] << 24) |
      (bytes[offset + 1] << 16) |
      (bytes[offset + 2] << 8) |
      bytes[offset + 3]) >>>
    0
  );
}

function readU32LE(bytes: Uint8Array, offset: number): number {
  return (
    (bytes[offset] |
      (bytes[offset + 1] << 8) |
      (bytes[offset + 2] << 16) |
      (bytes[offset + 3] << 24)) >>>
    0
  );
}

function readU16BE(bytes: Uint8Array, offset: number): number {
  return (bytes[offset] << 8) | bytes[offset + 1];
}

function readU16LE(bytes: Uint8Array, offset: number): number {
  return bytes[offset] | (bytes[offset + 1] << 8);
}

function detectIsobmffMime(bytes: Uint8Array): SupportedImageMime | null {
  if (bytes.length < 12 || readAscii(bytes, 4, 4) !== 'ftyp') return null;
  const boxSize = readU32BE(bytes, 0);
  const end = boxSize >= 12 ? Math.min(boxSize, bytes.length) : bytes.length;
  let hasAvif = false;
  let hasHeic = false;
  let hasHeif = false;

  const classify = (brand: string) => {
    if (brand === 'avif' || brand === 'avis') hasAvif = true;
    else if (
      brand === 'heic' ||
      brand === 'heix' ||
      brand === 'hevc' ||
      brand === 'hevx' ||
      brand === 'heim' ||
      brand === 'heis' ||
      brand === 'hevm' ||
      brand === 'hevs'
    ) {
      hasHeic = true;
    } else if (brand === 'mif1' || brand === 'msf1' || brand === 'heif') {
      hasHeif = true;
    }
  };

  classify(readAscii(bytes, 8, 4));
  for (let offset = 16; offset + 4 <= end; offset += 4) {
    classify(readAscii(bytes, offset, 4));
  }

  if (hasAvif) return 'image/avif';
  if (hasHeic) return 'image/heic';
  if (hasHeif) return 'image/heif';
  return null;
}

/**
 * Sniffs canonical image MIME type strictly from container/codestream magic bytes.
 */
export function detectImageMimeFromBytes(bytes: Uint8Array): SupportedImageMime | null {
  if (bytes.length < 2) return null;

  // PNG: 89 50 4E 47 0D 0A 1A 0A
  if (
    bytes.length >= 8 &&
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4e &&
    bytes[3] === 0x47 &&
    bytes[4] === 0x0d &&
    bytes[5] === 0x0a &&
    bytes[6] === 0x1a &&
    bytes[7] === 0x0a
  ) {
    return 'image/png';
  }

  // JPEG: FF D8 FF
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    return 'image/jpeg';
  }

  // WebP: RIFF....WEBP
  if (
    bytes.length >= 12 &&
    readAscii(bytes, 0, 4) === 'RIFF' &&
    readAscii(bytes, 8, 4) === 'WEBP'
  ) {
    return 'image/webp';
  }

  // JXL ISO-BMFF container: 00 00 00 0C 4A 58 4C 20 0D 0A 87 0A
  if (
    bytes.length >= 12 &&
    bytes[0] === 0x00 &&
    bytes[1] === 0x00 &&
    bytes[2] === 0x00 &&
    bytes[3] === 0x0c &&
    bytes[4] === 0x4a &&
    bytes[5] === 0x58 &&
    bytes[6] === 0x4c &&
    bytes[7] === 0x20 &&
    bytes[8] === 0x0d &&
    bytes[9] === 0x0a &&
    bytes[10] === 0x87 &&
    bytes[11] === 0x0a
  ) {
    return 'image/jxl';
  }

  // JXL naked codestream: FF 0A
  if (bytes[0] === 0xff && bytes[1] === 0x0a) {
    return 'image/jxl';
  }

  // BMP: 'BM' + supported DIB header size
  if (bytes.length >= 18 && bytes[0] === 0x42 && bytes[1] === 0x4d) {
    const dibSize = readU32LE(bytes, 14);
    if (VALID_BMP_DIB_SIZES.has(dibSize)) return 'image/bmp';
  }

  // Classic TIFF: II\x2A\x00 or MM\x00\x2A
  if (
    bytes.length >= 4 &&
    ((bytes[0] === 0x49 && bytes[1] === 0x49 && bytes[2] === 0x2a && bytes[3] === 0x00) ||
      (bytes[0] === 0x4d && bytes[1] === 0x4d && bytes[2] === 0x00 && bytes[3] === 0x2a))
  ) {
    return 'image/tiff';
  }

  // ISO-BMFF: AVIF / HEIC / HEIF
  return detectIsobmffMime(bytes);
}

/**
 * Formats expected to decode natively in modern browsers/WebView via `<img>`.
 * AVIF attempts native decode first and falls back to lazy libheif decoding if unsupported.
 */
export function isNativeFirstFormat(mime: SupportedImageMime): boolean {
  return (
    mime === 'image/png' ||
    mime === 'image/jpeg' ||
    mime === 'image/webp' ||
    mime === 'image/bmp' ||
    mime === 'image/avif'
  );
}

export function requiresLazyDecoder(mime: SupportedImageMime): boolean {
  return (
    mime === 'image/tiff' || mime === 'image/heic' || mime === 'image/heif' || mime === 'image/jxl'
  );
}

export function validateImageDimensions(width: number, height: number): void {
  if (
    !Number.isFinite(width) ||
    !Number.isFinite(height) ||
    width <= 0 ||
    height <= 0 ||
    width > MAX_DIMENSION ||
    height > MAX_DIMENSION ||
    width * height > MAX_PIXELS
  ) {
    throw new Error('Images must be at most 36 megapixels and 16,384 pixels per side.');
  }
}

/**
 * Extracts TIFF IFD0 Orientation tag (0x0112, values 1..8) from raw TIFF bytes,
 * `Exif\0\0`-prefixed bytes, or HEIF 4-byte-offset-prefixed EXIF payloads.
 */
export function parseExifOrientation(raw: Uint8Array): number {
  const isTiff = (buf: Uint8Array, start: number) =>
    start + 8 <= buf.length &&
    ((buf[start] === 0x49 &&
      buf[start + 1] === 0x49 &&
      buf[start + 2] === 0x2a &&
      buf[start + 3] === 0x00) ||
      (buf[start] === 0x4d &&
        buf[start + 1] === 0x4d &&
        buf[start + 2] === 0x00 &&
        buf[start + 3] === 0x2a));

  let start = 0;
  if (isTiff(raw, 0)) {
    start = 0;
  } else if (raw.length >= 14 && readAscii(raw, 0, 6) === 'Exif\0\0' && isTiff(raw, 6)) {
    start = 6;
  } else if (raw.length >= 12) {
    const offset = readU32BE(raw, 0);
    const candidate = 4 + offset;
    if (isTiff(raw, candidate)) start = candidate;
    else return 1;
  } else {
    return 1;
  }

  const littleEndian = raw[start] === 0x49;
  const u16 = (off: number) => (littleEndian ? readU16LE(raw, off) : readU16BE(raw, off));
  const u32 = (off: number) => (littleEndian ? readU32LE(raw, off) : readU32BE(raw, off));

  const ifd0Offset = u32(start + 4);
  const ifdPos = start + ifd0Offset;
  if (ifdPos + 2 > raw.length) return 1;
  const count = u16(ifdPos);
  for (let i = 0; i < count; i++) {
    const entry = ifdPos + 2 + i * 12;
    if (entry + 12 > raw.length) break;
    const tag = u16(entry);
    if (tag === 0x0112) {
      const value = u16(entry + 8);
      return value >= 1 && value <= 8 ? value : 1;
    }
  }
  return 1;
}

/**
 * Scans an ISO-BMFF container's `meta -> iprp -> ipco` boxes to check if container-level
 * rotation (`irot`) or mirror (`imir`) transforms exist. Per ISO/IEC 23008-12, `libheif`
 * applies `irot`/`imir` natively, so EXIF orientation should only be applied if absent.
 */
export function hasIsobmffOrientationTransform(bytes: Uint8Array): boolean {
  const walk = (start: number, end: number, depth: number): boolean => {
    if (depth > 8) return false;
    let pos = start;
    while (pos + 8 <= end) {
      let size = readU32BE(bytes, pos);
      const type = readAscii(bytes, pos + 4, 4);
      let headerLen = 8;
      if (size === 1) {
        if (pos + 16 > end) break;
        const high = readU32BE(bytes, pos + 8);
        const low = readU32BE(bytes, pos + 12);
        size = high * 0x100000000 + low;
        headerLen = 16;
      } else if (size === 0) {
        size = end - pos;
      }
      if (size < headerLen || pos + size > end) break;
      const boxEnd = pos + size;
      if (type === 'irot' || type === 'imir') return true;
      if (type === 'meta') {
        // FullBox: 4 bytes version+flags before child boxes.
        if (pos + headerLen + 4 <= boxEnd && walk(pos + headerLen + 4, boxEnd, depth + 1)) {
          return true;
        }
      } else if (type === 'iprp' || type === 'ipco') {
        if (walk(pos + headerLen, boxEnd, depth + 1)) return true;
      }
      pos = boxEnd;
    }
    return false;
  };
  return walk(0, bytes.length, 0);
}

/**
 * Fallback EXIF orientation search inside an ISO-BMFF file (used only when container
 * defines no `irot`/`imir` transforms).
 */
export function findEmbeddedExifOrientation(bytes: Uint8Array): number {
  for (let i = 0; i + 14 <= bytes.length; i++) {
    if (
      bytes[i] === 0x45 &&
      bytes[i + 1] === 0x78 &&
      bytes[i + 2] === 0x69 &&
      bytes[i + 3] === 0x66 &&
      bytes[i + 4] === 0x00 &&
      bytes[i + 5] === 0x00
    ) {
      const orientation = parseExifOrientation(bytes.subarray(i));
      if (orientation >= 1 && orientation <= 8) return orientation;
    }
  }
  return 1;
}

/**
 * Applies EXIF orientation (1..8) to a tightly packed RGBA8 buffer without loss.
 */
export function applyExifOrientation(
  data: Uint8ClampedArray,
  width: number,
  height: number,
  orientation: number,
): DecodedRgbaImage {
  if (orientation <= 1 || orientation > 8) return { data, width, height };
  const swapped = orientation >= 5 && orientation <= 8;
  const outWidth = swapped ? height : width;
  const outHeight = swapped ? width : height;
  const out = new Uint8ClampedArray(outWidth * outHeight * 4);

  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      let dx: number;
      let dy: number;
      switch (orientation) {
        case 2: // Mirror horizontal
          dx = width - 1 - x;
          dy = y;
          break;
        case 3: // Rotate 180
          dx = width - 1 - x;
          dy = height - 1 - y;
          break;
        case 4: // Mirror vertical
          dx = x;
          dy = height - 1 - y;
          break;
        case 5: // Mirror horizontal + rotate 270 CW (transpose)
          dx = y;
          dy = x;
          break;
        case 6: // Rotate 90 CW
          dx = height - 1 - y;
          dy = x;
          break;
        case 7: // Mirror horizontal + rotate 90 CW (transverse)
          dx = height - 1 - y;
          dy = width - 1 - x;
          break;
        case 8: // Rotate 270 CW
          dx = y;
          dy = width - 1 - x;
          break;
        default:
          dx = x;
          dy = y;
      }
      const src = (y * width + x) * 4;
      const dst = (dy * outWidth + dx) * 4;
      out[dst] = data[src];
      out[dst + 1] = data[src + 1];
      out[dst + 2] = data[src + 2];
      out[dst + 3] = data[src + 3];
    }
  }
  return { data: out, width: outWidth, height: outHeight };
}

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array): number {
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) c = CRC_TABLE[(c ^ bytes[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, payload: Uint8Array): Uint8Array {
  const chunk = new Uint8Array(12 + payload.length);
  const view = new DataView(chunk.buffer);
  view.setUint32(0, payload.length);
  for (let i = 0; i < 4; i++) chunk[4 + i] = type.charCodeAt(i);
  chunk.set(payload, 8);
  view.setUint32(8 + payload.length, crc32(chunk.subarray(4, 8 + payload.length)));
  return chunk;
}

/**
 * Pure-JS lossless RGBA8 PNG encoder using uncompressed DEFLATE stored blocks.
 * Guarantees 1:1 bit-exact RGBA encoding (including semi-transparent pixels) with
 * zero dependency on canvas premultiplication or DOM APIs.
 */
export function encodeStoredPng(
  data: Uint8ClampedArray,
  width: number,
  height: number,
): Uint8Array {
  const rowBytes = width * 4 + 1;
  const raw = new Uint8Array(rowBytes * height);
  for (let y = 0; y < height; y++) {
    const rowStart = y * rowBytes;
    raw[rowStart] = 0; // Filter type 0 (None)
    raw.set(data.subarray(y * width * 4, (y + 1) * width * 4), rowStart + 1);
  }

  // Zlib stream with stored (uncompressed) DEFLATE blocks (max 65535 bytes per block).
  const maxBlock = 65535;
  const blockCount = Math.max(1, Math.ceil(raw.length / maxBlock));
  const zlib = new Uint8Array(2 + raw.length + blockCount * 5 + 4);
  zlib[0] = 0x78; // CMF: deflate, 32K window
  zlib[1] = 0x01; // FLG: no dict, check bits
  let zPos = 2;
  let s1 = 1;
  let s2 = 0;
  for (let offset = 0; offset < raw.length;) {
    const len = Math.min(maxBlock, raw.length - offset);
    const isFinal = offset + len >= raw.length ? 1 : 0;
    zlib[zPos++] = isFinal;
    zlib[zPos++] = len & 0xff;
    zlib[zPos++] = (len >>> 8) & 0xff;
    const nlen = ~len & 0xffff;
    zlib[zPos++] = nlen & 0xff;
    zlib[zPos++] = (nlen >>> 8) & 0xff;
    for (let i = 0; i < len; i++) {
      const b = raw[offset + i];
      zlib[zPos++] = b;
      s1 = (s1 + b) % 65521;
      s2 = (s2 + s1) % 65521;
    }
    offset += len;
  }
  const adler = ((s2 << 16) | s1) >>> 0;
  const zView = new DataView(zlib.buffer);
  zView.setUint32(zPos, adler);

  const ihdr = new Uint8Array(13);
  const ihdrView = new DataView(ihdr.buffer);
  ihdrView.setUint32(0, width);
  ihdrView.setUint32(4, height);
  ihdr[8] = 8; // 8-bit depth
  ihdr[9] = 6; // RGBA color type

  const signature = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdrChunk = pngChunk('IHDR', ihdr);
  const idatChunk = pngChunk('IDAT', zlib);
  const iendChunk = pngChunk('IEND', new Uint8Array(0));

  const out = new Uint8Array(
    signature.length + ihdrChunk.length + idatChunk.length + iendChunk.length,
  );
  let pos = 0;
  for (const part of [signature, ihdrChunk, idatChunk, iendChunk]) {
    out.set(part, pos);
    pos += part.length;
  }
  return out;
}

/**
 * Converts decoded RGBA8 pixels into a lossless `image/png` Blob for browser display.
 * Uses native `canvas.toBlob('image/png')` for opaque images (compact + async C++ zlib)
 * and falls back to bit-exact `encodeStoredPng` for semi-transparent images or non-DOM runtimes.
 */
export async function rgbaToLosslessPngBlob(image: DecodedRgbaImage): Promise<Blob> {
  const { data, width, height } = image;
  let hasSemiTransparent = false;
  for (let i = 3; i < data.length; i += 4) {
    const a = data[i];
    if (a > 0 && a < 255) {
      hasSemiTransparent = true;
      break;
    }
  }
  if (!hasSemiTransparent && typeof document !== 'undefined') {
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext('2d');
    if (context && typeof canvas.toBlob === 'function') {
      const copy = new Uint8ClampedArray(data.length);
      copy.set(data);
      context.putImageData(new ImageData(copy, width, height), 0, 0);
      const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'));
      if (blob) return blob;
    }
  }
  const pngBytes = encodeStoredPng(data, width, height);
  return new Blob([pngBytes as BlobPart], { type: 'image/png' });
}
