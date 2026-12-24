import { describe, expect, it } from 'vitest';
import { emptyMetadata, imageMetadataSchema } from '../../shared/model';
import { detailsDisplayOrder } from '../../src/lib/alignment';
import {
  EMBEDDED_METADATA_FORMAT,
  EMBEDDED_METADATA_VERSION,
  embeddedToImageMetadata,
  embeddedToSessionMetadata,
  extractEmbeddedMetadataFromBytes,
  maybePopulateSessionMetadata,
} from '../../src/lib/embedded-metadata';

const utf8 = new TextEncoder();

// Minimal valid 1x1 PNG (matches windows/src/embedded_metadata.rs test fixtures)
const MINIMAL_PNG = Uint8Array.from(
  Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
    'base64',
  ),
);

// Minimal valid 1x1 JPEG
const MINIMAL_JPEG = Uint8Array.from(
  Buffer.from(
    '/9j/4AAQSkZJRgABAQEASABIAAD/2wBDAP//////////////////////////////////////////////////////////////////////////////////////wgALCAABAAEBAREA/8QAFBABAAAAAAAAAAAAAAAAAAAAAP/aAAgBAQABPxA=',
    'base64',
  ),
);

// Minimal valid 1x1 lossless WebP (VP8L)
const MINIMAL_WEBP = Uint8Array.from(
  Buffer.from('UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=', 'base64'),
);

function crc32(parts: Uint8Array[]): number {
  let crc = 0xffffffff;
  for (const part of parts) {
    for (const byte of part) {
      crc ^= byte;
      for (let i = 0; i < 8; i++) {
        crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
      }
    }
  }
  return ~crc >>> 0;
}

function buildPngWithItxt(
  original: Uint8Array,
  payloadBytes: Uint8Array,
  options?: { compressionFlag?: number; keyword?: string },
): Uint8Array {
  const keyword = utf8.encode(options?.keyword ?? 'UpscaleCompare');
  const compressionFlag = options?.compressionFlag ?? 0;
  const chunkData = new Uint8Array(keyword.length + 5 + payloadBytes.length);
  chunkData.set(keyword, 0);
  chunkData[keyword.length] = 0; // keyword NUL
  chunkData[keyword.length + 1] = compressionFlag;
  chunkData[keyword.length + 2] = 0; // compression method
  chunkData[keyword.length + 3] = 0; // empty language tag NUL
  chunkData[keyword.length + 4] = 0; // empty translated keyword NUL
  chunkData.set(payloadBytes, keyword.length + 5);

  const chunkType = utf8.encode('iTXt');
  const chunk = new Uint8Array(12 + chunkData.length);
  const view = new DataView(chunk.buffer);
  view.setUint32(0, chunkData.length, false);
  chunk.set(chunkType, 4);
  chunk.set(chunkData, 8);
  view.setUint32(8 + chunkData.length, crc32([chunkType, chunkData]), false);

  // Insert right before IEND (last 12 bytes of MINIMAL_PNG)
  const iendStart = original.length - 12;
  const out = new Uint8Array(original.length + chunk.length);
  out.set(original.subarray(0, iendStart), 0);
  out.set(chunk, iendStart);
  out.set(original.subarray(iendStart), iendStart + chunk.length);
  return out;
}

function buildJpegWithApp1(original: Uint8Array, payloadBytes: Uint8Array): Uint8Array {
  const prefix = utf8.encode('UpscaleCompare\0');
  const segLen = 2 + prefix.length + payloadBytes.length;
  const seg = new Uint8Array(2 + segLen);
  seg[0] = 0xff;
  seg[1] = 0xe1;
  seg[2] = (segLen >> 8) & 0xff;
  seg[3] = segLen & 0xff;
  seg.set(prefix, 4);
  seg.set(payloadBytes, 4 + prefix.length);

  // Insert right after SOI (first 2 bytes)
  const out = new Uint8Array(original.length + seg.length);
  out.set(original.subarray(0, 2), 0);
  out.set(seg, 2);
  out.set(original.subarray(2), 2 + seg.length);
  return out;
}

function buildWebpWithUscm(original: Uint8Array, payloadBytes: Uint8Array): Uint8Array {
  const paddedLen = payloadBytes.length + (payloadBytes.length & 1);
  const chunk = new Uint8Array(8 + paddedLen);
  chunk.set(utf8.encode('USCM'), 0);
  new DataView(chunk.buffer).setUint32(4, payloadBytes.length, true);
  chunk.set(payloadBytes, 8);

  const out = new Uint8Array(original.length + chunk.length);
  out.set(original, 0);
  out.set(chunk, original.length);
  new DataView(out.buffer).setUint32(4, out.length - 8, true);
  return out;
}

describe('embedded metadata extraction (read-only, windows/ compatible)', () => {
  const samplePayload = {
    format: EMBEDDED_METADATA_FORMAT,
    version: EMBEDDED_METADATA_VERSION,
    label: 'FSR 3.1.4 Quality · 1440p → 4K',
    technology: 'FSR 3.1.4',
    input: 'DLSS',
    preset: 'Quality',
    rendering_resolution: '2560x1440',
    game: 'Cyberpunk 2077',
    gpu: 'NVIDIA GeForce RTX 5080',
  };
  const sampleBytes = utf8.encode(JSON.stringify(samplePayload));

  it('extracts Upscale Compare metadata from PNG iTXt chunk', () => {
    const png = buildPngWithItxt(MINIMAL_PNG, sampleBytes);
    const parsed = extractEmbeddedMetadataFromBytes('image/png', png);
    expect(parsed).toEqual(samplePayload);
    expect(embeddedToImageMetadata(parsed!)).toEqual({
      technology: 'FSR 3.1.4',
      input: 'DLSS',
      preset: 'Quality',
      renderingResolution: '2560x1440',
    });
    expect(embeddedToSessionMetadata(parsed!)).toEqual({
      game: 'Cyberpunk 2077',
      gpu: 'NVIDIA GeForce RTX 5080',
    });
  });

  it('extracts Upscale Compare metadata from JPEG APP1 marker', () => {
    const jpeg = buildJpegWithApp1(MINIMAL_JPEG, sampleBytes);
    const parsed = extractEmbeddedMetadataFromBytes('image/jpeg', jpeg);
    expect(parsed).toEqual(samplePayload);
  });

  it('extracts Upscale Compare metadata from WebP USCM RIFF chunk (including odd-length padding)', () => {
    const oddPayload = utf8.encode(JSON.stringify({ ...samplePayload, preset: 'Ultra' }));
    const webp = buildWebpWithUscm(MINIMAL_WEBP, oddPayload);
    const parsed = extractEmbeddedMetadataFromBytes('image/webp', webp);
    expect(parsed?.label).toBe(samplePayload.label);
    expect(parsed?.preset).toBe('Ultra');
    expect(parsed?.input).toBe('DLSS');
  });

  it('returns null gracefully for absent, unsupported, malformed, or wrong-version metadata', () => {
    expect(extractEmbeddedMetadataFromBytes('image/png', MINIMAL_PNG)).toBeNull();
    expect(extractEmbeddedMetadataFromBytes('image/jpeg', MINIMAL_JPEG)).toBeNull();
    expect(extractEmbeddedMetadataFromBytes('image/webp', MINIMAL_WEBP)).toBeNull();
    expect(
      extractEmbeddedMetadataFromBytes('image/avif', buildPngWithItxt(MINIMAL_PNG, sampleBytes)),
    ).toBeNull();

    const badJson = buildPngWithItxt(MINIMAL_PNG, utf8.encode('{broken'));
    expect(extractEmbeddedMetadataFromBytes('image/png', badJson)).toBeNull();

    const wrongVersion = buildJpegWithApp1(
      MINIMAL_JPEG,
      utf8.encode(JSON.stringify({ ...samplePayload, version: 99 })),
    );
    expect(extractEmbeddedMetadataFromBytes('image/jpeg', wrongVersion)).toBeNull();

    const wrongFormat = buildWebpWithUscm(
      MINIMAL_WEBP,
      utf8.encode(JSON.stringify({ ...samplePayload, format: 'other-tool' })),
    );
    expect(extractEmbeddedMetadataFromBytes('image/webp', wrongFormat)).toBeNull();

    const compressedItxt = buildPngWithItxt(MINIMAL_PNG, sampleBytes, { compressionFlag: 1 });
    expect(extractEmbeddedMetadataFromBytes('image/png', compressedItxt)).toBeNull();

    const wrongFieldType = buildPngWithItxt(
      MINIMAL_PNG,
      utf8.encode(JSON.stringify({ ...samplePayload, input: 1234 })),
    );
    expect(extractEmbeddedMetadataFromBytes('image/png', wrongFieldType)).toBeNull();

    const truncatedPng = buildPngWithItxt(MINIMAL_PNG, sampleBytes).subarray(0, 40);
    expect(extractEmbeddedMetadataFromBytes('image/png', truncatedPng)).toBeNull();
  });

  it('sanitizes control characters and enforces field length limits', () => {
    const dirty = utf8.encode(
      JSON.stringify({
        format: EMBEDDED_METADATA_FORMAT,
        version: EMBEDDED_METADATA_VERSION,
        label: `  DLSS\u0007 ${'x'.repeat(200)}  `,
        input: '  XeSS\u0000  ',
        technology: '  DLSS 4  ',
      }),
    );
    const parsed = extractEmbeddedMetadataFromBytes(
      'image/png',
      buildPngWithItxt(MINIMAL_PNG, dirty),
    );
    expect(parsed).not.toBeNull();
    expect(parsed!.label.length).toBe(120);
    expect(parsed!.label).not.toContain('\u0007');
    expect(parsed!.input).toBe('XeSS');
    expect(parsed!.technology).toBe('DLSS 4');
    expect(parsed!.preset).toBe('');
  });
});

describe('maybePopulateSessionMetadata', () => {
  it('populates empty game and gpu when batch games agree case-insensitively', () => {
    const populated = maybePopulateSessionMetadata(emptyMetadata(), [
      { game: 'Cyberpunk 2077', gpu: 'RTX 5080' },
      { game: 'cyberpunk 2077', gpu: 'RTX 5090' },
    ]);
    expect(populated.game).toBe('Cyberpunk 2077');
    expect(populated.gpu).toBe('RTX 5080');
  });

  it('leaves game empty when loaded batch has conflicting games, and never overwrites manual entries', () => {
    const ambiguous = maybePopulateSessionMetadata(emptyMetadata(), [
      { game: 'Cyberpunk 2077', gpu: 'RTX 5080' },
      { game: 'Alan Wake 2', gpu: 'RTX 5080' },
    ]);
    expect(ambiguous.game).toBe('');
    expect(ambiguous.gpu).toBe('RTX 5080');

    const manual = { ...emptyMetadata(), game: 'My Game', gpu: 'My GPU' };
    const preserved = maybePopulateSessionMetadata(manual, [
      { game: 'Cyberpunk 2077', gpu: 'RTX 5080' },
    ]);
    expect(preserved).toEqual(manual);
  });
});

describe('detailsDisplayOrder and imageMetadataSchema compatibility', () => {
  it('orders active slots first in exact active order, then remaining images in Manage Images order', () => {
    expect(detailsDisplayOrder(1, [0])).toEqual([{ imageIndex: 0, activeSlot: 0 }]);
    expect(detailsDisplayOrder(4, [2, 0])).toEqual([
      { imageIndex: 2, activeSlot: 0 },
      { imageIndex: 0, activeSlot: 1 },
      { imageIndex: 1, activeSlot: null },
      { imageIndex: 3, activeSlot: null },
    ]);
    expect(detailsDisplayOrder(5, [4, 1, 3])).toEqual([
      { imageIndex: 4, activeSlot: 0 },
      { imageIndex: 1, activeSlot: 1 },
      { imageIndex: 3, activeSlot: 2 },
      { imageIndex: 0, activeSlot: null },
      { imageIndex: 2, activeSlot: null },
    ]);
  });

  it('defaults missing input field for older persisted sessions', () => {
    const parsed = imageMetadataSchema.parse({
      technology: 'DLSS',
      preset: 'Quality',
      renderingResolution: '1920x1080',
    });
    expect(parsed).toEqual({
      technology: 'DLSS',
      input: '',
      preset: 'Quality',
      renderingResolution: '1920x1080',
    });
  });
});
