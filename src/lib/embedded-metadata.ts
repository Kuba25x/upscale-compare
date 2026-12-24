import type { ImageMetadata, Metadata, SupportedImageMime } from '../../shared/model';

export const EMBEDDED_METADATA_FORMAT = 'upscale-compare-image-metadata' as const;
export const EMBEDDED_METADATA_VERSION = 1 as const;

const PNG_SIGNATURE = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const PNG_ITXT_TYPE = new Uint8Array([0x69, 0x54, 0x58, 0x74]); // "iTXt"
const PNG_IEND_TYPE = new Uint8Array([0x49, 0x45, 0x4e, 0x44]); // "IEND"
const PNG_ITXT_KEYWORD = new TextEncoder().encode('UpscaleCompare');
const JPEG_APP1_PREFIX = new TextEncoder().encode('UpscaleCompare\0');
const WEBP_RIFF = new Uint8Array([0x52, 0x49, 0x46, 0x46]); // "RIFF"
const WEBP_WEBP = new Uint8Array([0x57, 0x45, 0x42, 0x50]); // "WEBP"
const WEBP_CHUNK_FOURCC = new Uint8Array([0x55, 0x53, 0x43, 0x4d]); // "USCM"
const MAX_EMBEDDED_JSON_BYTES = 60_000;
const MAX_LABEL_CHARS = 120;

const CONTROL_CHARS_RE = /[\u0000-\u0008\u000b\u000c\u000e-\u001f]/g;
const utf8Decoder = new TextDecoder('utf-8', { fatal: true });

export interface EmbeddedImageMetadata {
  format: typeof EMBEDDED_METADATA_FORMAT;
  version: typeof EMBEDDED_METADATA_VERSION;
  label: string;
  technology: string;
  input: string;
  preset: string;
  rendering_resolution: string;
  game: string;
  gpu: string;
}

export interface EmbeddedSessionMetadata {
  game: string;
  gpu: string;
}

function bytesEqualAt(haystack: Uint8Array, offset: number, needle: Uint8Array): boolean {
  if (offset < 0 || offset + needle.length > haystack.length) return false;
  for (let i = 0; i < needle.length; i++) {
    if (haystack[offset + i] !== needle[i]) return false;
  }
  return true;
}

export function sanitizeEmbeddedText(value: string, maxChars: number): string {
  const cleaned = value.replace(CONTROL_CHARS_RE, '').trim();
  if (cleaned.length <= maxChars) return cleaned;
  // Truncate without splitting UTF-16 surrogate pairs while staying within maxChars.
  let out = '';
  for (const ch of cleaned) {
    if (out.length + ch.length > maxChars) break;
    out += ch;
  }
  return out.trim();
}

export function supportsEmbeddedMetadata(
  mime: string,
): mime is 'image/png' | 'image/jpeg' | 'image/webp' {
  return mime === 'image/png' || mime === 'image/jpeg' || mime === 'image/webp';
}

function extractPngItxt(bytes: Uint8Array): Uint8Array | null {
  if (bytes.length < PNG_SIGNATURE.length || !bytesEqualAt(bytes, 0, PNG_SIGNATURE)) {
    return null;
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let pos = 8;
  while (pos + 12 <= bytes.length) {
    const len = view.getUint32(pos, false);
    const chunkEnd = pos + 12 + len;
    if (chunkEnd > bytes.length || chunkEnd < pos + 12) return null;

    if (
      bytesEqualAt(bytes, pos + 4, PNG_ITXT_TYPE) &&
      len > PNG_ITXT_KEYWORD.length &&
      bytesEqualAt(bytes, pos + 8, PNG_ITXT_KEYWORD) &&
      bytes[pos + 8 + PNG_ITXT_KEYWORD.length] === 0
    ) {
      const dataStart = pos + 8;
      const dataEnd = dataStart + len;
      const afterKw = dataStart + PNG_ITXT_KEYWORD.length + 1;
      // compression_flag (0 = uncompressed), compression_method (0), language_tag + NUL, translated_keyword + NUL
      if (dataEnd - afterKw < 4 || bytes[afterKw] !== 0 || bytes[afterKw + 1] !== 0) {
        return null;
      }
      const afterComp = afterKw + 2;
      const langNul = bytes.indexOf(0, afterComp);
      if (langNul === -1 || langNul >= dataEnd) return null;
      const transNul = bytes.indexOf(0, langNul + 1);
      if (transNul === -1 || transNul >= dataEnd) return null;
      return bytes.subarray(transNul + 1, dataEnd);
    }

    if (bytesEqualAt(bytes, pos + 4, PNG_IEND_TYPE)) break;
    pos = chunkEnd;
  }
  return null;
}

function extractJpegApp1(bytes: Uint8Array): Uint8Array | null {
  if (bytes.length < 4 || bytes[0] !== 0xff || bytes[1] !== 0xd8) return null;
  let pos = 2;
  while (pos + 2 <= bytes.length) {
    if (bytes[pos] !== 0xff) return null;
    while (pos < bytes.length && bytes[pos] === 0xff) pos++;
    if (pos >= bytes.length) return null;
    const marker = bytes[pos++];
    // Start of Scan (0xDA) or End of Image (0xD9)
    if (marker === 0xda || marker === 0xd9) return null;
    // Standalone markers without length (RST0..RST7, SOI, TEM)
    if ((marker >= 0xd0 && marker <= 0xd8) || marker === 0x01) continue;
    if (pos + 2 > bytes.length) return null;
    const segLen = (bytes[pos] << 8) | bytes[pos + 1];
    if (segLen < 2 || pos + segLen > bytes.length) return null;
    const payloadStart = pos + 2;
    const payloadEnd = pos + segLen;
    if (
      marker === 0xe1 &&
      payloadEnd - payloadStart >= JPEG_APP1_PREFIX.length &&
      bytesEqualAt(bytes, payloadStart, JPEG_APP1_PREFIX)
    ) {
      return bytes.subarray(payloadStart + JPEG_APP1_PREFIX.length, payloadEnd);
    }
    pos += segLen;
  }
  return null;
}

function extractWebpChunk(bytes: Uint8Array): Uint8Array | null {
  if (
    bytes.length < 12 ||
    !bytesEqualAt(bytes, 0, WEBP_RIFF) ||
    !bytesEqualAt(bytes, 8, WEBP_WEBP)
  ) {
    return null;
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const riffSize = view.getUint32(4, true);
  const riffEnd = Math.min(riffSize + 8, bytes.length);
  let pos = 12;
  while (pos + 8 <= riffEnd) {
    const len = view.getUint32(pos + 4, true);
    const dataStart = pos + 8;
    const dataEnd = dataStart + len;
    if (dataEnd > riffEnd || dataEnd < dataStart) return null;
    if (bytesEqualAt(bytes, pos, WEBP_CHUNK_FOURCC)) {
      return bytes.subarray(dataStart, dataEnd);
    }
    // RIFF chunks are padded to even byte boundaries.
    pos = dataEnd + (len & 1);
  }
  return null;
}

function readOptionalString(record: Record<string, unknown>, key: string): string | null {
  const value = record[key];
  if (value === undefined) return '';
  return typeof value === 'string' ? value : null;
}

function parsePayloadJson(jsonBytes: Uint8Array): EmbeddedImageMetadata | null {
  if (jsonBytes.length === 0 || jsonBytes.length > MAX_EMBEDDED_JSON_BYTES) return null;
  let raw: unknown;
  try {
    raw = JSON.parse(utf8Decoder.decode(jsonBytes));
  } catch {
    return null;
  }
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const record = raw as Record<string, unknown>;
  if (record.format !== EMBEDDED_METADATA_FORMAT || record.version !== EMBEDDED_METADATA_VERSION) {
    return null;
  }

  const label = readOptionalString(record, 'label');
  const technology = readOptionalString(record, 'technology');
  const input = readOptionalString(record, 'input');
  const preset = readOptionalString(record, 'preset');
  const renderingResolution = readOptionalString(record, 'rendering_resolution');
  const game = readOptionalString(record, 'game');
  const gpu = readOptionalString(record, 'gpu');

  if (
    label === null ||
    technology === null ||
    input === null ||
    preset === null ||
    renderingResolution === null ||
    game === null ||
    gpu === null
  ) {
    return null;
  }

  return {
    format: EMBEDDED_METADATA_FORMAT,
    version: EMBEDDED_METADATA_VERSION,
    label: sanitizeEmbeddedText(label, MAX_LABEL_CHARS),
    technology: sanitizeEmbeddedText(technology, 80),
    input: sanitizeEmbeddedText(input, 80),
    preset: sanitizeEmbeddedText(preset, 80),
    rendering_resolution: sanitizeEmbeddedText(renderingResolution, 80),
    game: sanitizeEmbeddedText(game, 120),
    gpu: sanitizeEmbeddedText(gpu, 160),
  };
}

/**
 * Read-only extraction of Upscale Compare embedded metadata from PNG (`iTXt`),
 * JPEG (`APP1`), and WebP (`USCM` RIFF chunk) container bytes.
 * Returns `null` for unsupported formats or absent/malformed metadata without throwing.
 */
export function extractEmbeddedMetadataFromBytes(
  mime: SupportedImageMime | string,
  bytes: Uint8Array,
): EmbeddedImageMetadata | null {
  if (!supportsEmbeddedMetadata(mime)) return null;
  let jsonBytes: Uint8Array | null = null;
  if (mime === 'image/png') jsonBytes = extractPngItxt(bytes);
  else if (mime === 'image/jpeg') jsonBytes = extractJpegApp1(bytes);
  else if (mime === 'image/webp') jsonBytes = extractWebpChunk(bytes);
  if (!jsonBytes) return null;
  return parsePayloadJson(jsonBytes);
}

export function embeddedToImageMetadata(meta: EmbeddedImageMetadata): ImageMetadata {
  return {
    technology: sanitizeEmbeddedText(meta.technology, 80),
    input: sanitizeEmbeddedText(meta.input, 80),
    preset: sanitizeEmbeddedText(meta.preset, 80),
    renderingResolution: sanitizeEmbeddedText(meta.rendering_resolution, 80),
  };
}

export function embeddedToSessionMetadata(
  meta: EmbeddedImageMetadata,
): EmbeddedSessionMetadata | null {
  const game = sanitizeEmbeddedText(meta.game, 120);
  const gpu = sanitizeEmbeddedText(meta.gpu, 160);
  if (!game && !gpu) return null;
  return { game, gpu };
}

/**
 * Populates empty session-level `Game title` (when all non-empty embedded games in the batch
 * agree unambiguously, case-insensitively) and `GPU / hardware` (first non-empty) without
 * overwriting values already entered in the session.
 */
export function maybePopulateSessionMetadata(
  target: Metadata,
  embedded: readonly EmbeddedSessionMetadata[],
): Metadata {
  if (embedded.length === 0) return target;
  let nextGame = target.game;
  let nextGpu = target.gpu;

  if (!nextGame.trim()) {
    let uniqueGame: string | null = null;
    let ambiguous = false;
    for (const item of embedded) {
      const game = sanitizeEmbeddedText(item.game, 120);
      if (!game) continue;
      if (uniqueGame === null) {
        uniqueGame = game;
      } else if (uniqueGame.toLowerCase() !== game.toLowerCase()) {
        ambiguous = true;
        break;
      }
    }
    if (!ambiguous && uniqueGame !== null) {
      nextGame = uniqueGame;
    }
  }

  if (!nextGpu.trim()) {
    for (const item of embedded) {
      const gpu = sanitizeEmbeddedText(item.gpu, 160);
      if (gpu) {
        nextGpu = gpu;
        break;
      }
    }
  }

  if (nextGame === target.game && nextGpu === target.gpu) return target;
  return { ...target, game: nextGame, gpu: nextGpu };
}

const sessionMetadataByImage = new WeakMap<object, EmbeddedSessionMetadata>();

export function attachEmbeddedSessionMetadata(
  image: object,
  sessionMetadata: EmbeddedSessionMetadata | null,
): void {
  if (sessionMetadata && (sessionMetadata.game || sessionMetadata.gpu)) {
    sessionMetadataByImage.set(image, sessionMetadata);
  }
}

export function getEmbeddedSessionMetadata(images: readonly object[]): EmbeddedSessionMetadata[] {
  const result: EmbeddedSessionMetadata[] = [];
  for (const image of images) {
    const meta = sessionMetadataByImage.get(image);
    if (meta) result.push(meta);
  }
  return result;
}
