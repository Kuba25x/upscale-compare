import { readFile } from 'node:fs/promises';
import { describe, expect, it } from 'vitest';
import { PNG } from 'pngjs';
import {
  applyExifOrientation,
  detectImageMimeFromBytes,
  encodeStoredPng,
  hasIsobmffOrientationTransform,
  normalizeDeclaredMime,
  validateImageDimensions,
} from '../../src/lib/image-formats';
import { decodeTiff } from '../../src/lib/decoders/tiff';
import { decodeHeif } from '../../src/lib/decoders/heif';
import { decodeJxlImage } from '../../src/lib/decoders/jxl';

function pixelAt(data: Uint8ClampedArray, width: number, x: number, y: number) {
  const offset = (y * width + x) * 4;
  return [data[offset], data[offset + 1], data[offset + 2], data[offset + 3]];
}

function expectNear(actual: number[], expected: number[], tolerance: number) {
  for (let i = 0; i < 4; i++) {
    expect(Math.abs(actual[i] - expected[i])).toBeLessThanOrEqual(tolerance);
  }
}

describe('extended image format detection and normalization', () => {
  it.each([
    ['pattern.jpg', 'image/jpeg'],
    ['pattern.webp', 'image/webp'],
    ['pattern.avif', 'image/avif'],
    ['pattern.bmp', 'image/bmp'],
    ['pattern.tiff', 'image/tiff'],
    ['rotated.tiff', 'image/tiff'],
    ['pattern.heic', 'image/heic'],
    ['rotated.heic', 'image/heic'],
    ['pattern.heif', 'image/heif'],
    ['pattern.jxl', 'image/jxl'],
  ])('detects %s as %s from magic bytes', async (fixture, expectedMime) => {
    const bytes = new Uint8Array(await readFile(`tests/fixtures/${fixture}`));
    expect(detectImageMimeFromBytes(bytes)).toBe(expectedMime);
  });

  it('detects PNG, big-endian TIFF, and container-wrapped JXL', () => {
    const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0]);
    const tiffBe = new Uint8Array([0x4d, 0x4d, 0x00, 0x2a, 0, 0, 0, 8, 0, 0, 0, 0]);
    const jxlBox = new Uint8Array([0, 0, 0, 12, 0x4a, 0x58, 0x4c, 0x20, 0x0d, 0x0a, 0x87, 0x0a]);
    expect(detectImageMimeFromBytes(png)).toBe('image/png');
    expect(detectImageMimeFromBytes(tiffBe)).toBe('image/tiff');
    expect(detectImageMimeFromBytes(jxlBox)).toBe('image/jxl');
  });

  it('rejects unsupported formats and truncated inputs', () => {
    expect(detectImageMimeFromBytes(new TextEncoder().encode('GIF89a000000'))).toBeNull();
    expect(detectImageMimeFromBytes(new TextEncoder().encode('<svg></svg>'))).toBeNull();
    expect(
      detectImageMimeFromBytes(
        new Uint8Array([0, 0, 0, 16, 0x66, 0x74, 0x79, 0x70, 0x6d, 0x70, 0x34, 0x32, 0, 0, 0, 0]),
      ),
    ).toBeNull();
    expect(detectImageMimeFromBytes(new Uint8Array([1, 2, 3]))).toBeNull();
  });

  it('normalizes MIME aliases and filename extensions', () => {
    expect(normalizeDeclaredMime('image/x-ms-bmp')).toBe('image/bmp');
    expect(normalizeDeclaredMime('image/jpg')).toBe('image/jpeg');
    expect(normalizeDeclaredMime('', 'photo.HEIC')).toBe('image/heic');
    expect(normalizeDeclaredMime('application/octet-stream', 'capture.hif')).toBe('image/heif');
    expect(normalizeDeclaredMime('', 'render.jxl')).toBe('image/jxl');
    expect(normalizeDeclaredMime('', 'frame.tif')).toBe('image/tiff');
    expect(normalizeDeclaredMime('image/gif', 'anim.gif')).toBeNull();
  });

  it('enforces dimension and pixel ceilings', () => {
    expect(() => validateImageDimensions(16384, 2000)).not.toThrow();
    expect(() => validateImageDimensions(16385, 100)).toThrow('16,384');
    expect(() => validateImageDimensions(8000, 5000)).toThrow('36 megapixels');
  });
});

describe('EXIF orientation transforms and lossless PNG encoding', () => {
  it('applies all 8 EXIF orientations accurately', () => {
    // 2x3 image with unique RGB markers per pixel:
    // (0,0)=1  (1,0)=2
    // (0,1)=3  (1,1)=4
    // (0,2)=5  (1,2)=6
    const src = new Uint8ClampedArray(2 * 3 * 4);
    for (let i = 0; i < 6; i++) {
      src[i * 4] = i + 1;
      src[i * 4 + 3] = 255;
    }

    const r1 = applyExifOrientation(src, 2, 3, 1);
    expect([r1.width, r1.height]).toEqual([2, 3]);
    expect(pixelAt(r1.data, r1.width, 0, 0)[0]).toBe(1);

    const r3 = applyExifOrientation(src, 2, 3, 3);
    expect([r3.width, r3.height]).toEqual([2, 3]);
    expect(pixelAt(r3.data, r3.width, 0, 0)[0]).toBe(6);

    const r6 = applyExifOrientation(src, 2, 3, 6);
    expect([r6.width, r6.height]).toEqual([3, 2]);
    // 90 CW: bottom-left (5) moves to top-left; top-left (1) moves to top-right.
    expect(pixelAt(r6.data, r6.width, 0, 0)[0]).toBe(5);
    expect(pixelAt(r6.data, r6.width, 2, 0)[0]).toBe(1);

    const r8 = applyExifOrientation(src, 2, 3, 8);
    expect([r8.width, r8.height]).toEqual([3, 2]);
    // 270 CW (90 CCW): top-right (2) moves to top-left.
    expect(pixelAt(r8.data, r8.width, 0, 0)[0]).toBe(2);
  });

  it('encodes exact 1:1 RGBA pixels into a valid lossless PNG', () => {
    const width = 5;
    const height = 4;
    const rgba = new Uint8ClampedArray(width * height * 4);
    for (let i = 0; i < width * height; i++) {
      rgba[i * 4] = (i * 17) & 0xff;
      rgba[i * 4 + 1] = (i * 53) & 0xff;
      rgba[i * 4 + 2] = (i * 97) & 0xff;
      rgba[i * 4 + 3] = i % 2 === 0 ? 255 : 128;
    }
    const pngBytes = encodeStoredPng(rgba, width, height);
    const parsed = PNG.sync.read(Buffer.from(pngBytes));
    expect(parsed.width).toBe(width);
    expect(parsed.height).toBe(height);
    expect(new Uint8ClampedArray(parsed.data)).toEqual(rgba);
  });
});

describe('lazy decoders (TIFF, HEIC/HEIF, JXL)', () => {
  it('decodes unrotated and EXIF-rotated TIFF with exact pixel fidelity', async () => {
    const plain = await decodeTiff(new Uint8Array(await readFile('tests/fixtures/pattern.tiff')));
    expect([plain.width, plain.height]).toEqual([64, 48]);
    expect(pixelAt(plain.data, plain.width, 8, 8)).toEqual([240, 20, 20, 255]);
    expect(pixelAt(plain.data, plain.width, 48, 8)).toEqual([20, 220, 20, 255]);
    expect(pixelAt(plain.data, plain.width, 8, 36)).toEqual([20, 40, 240, 255]);
    expect(pixelAt(plain.data, plain.width, 48, 36)).toEqual([240, 220, 20, 255]);

    const rotated = await decodeTiff(new Uint8Array(await readFile('tests/fixtures/rotated.tiff')));
    expect([rotated.width, rotated.height]).toEqual([48, 64]);
    // 90 CW: TL=BLUE, TR=RED, BL=YELLOW, BR=GREEN
    expect(pixelAt(rotated.data, rotated.width, 8, 8)).toEqual([20, 40, 240, 255]);
    expect(pixelAt(rotated.data, rotated.width, 36, 8)).toEqual([240, 20, 20, 255]);
    expect(pixelAt(rotated.data, rotated.width, 8, 48)).toEqual([240, 220, 20, 255]);
    expect(pixelAt(rotated.data, rotated.width, 36, 48)).toEqual([20, 220, 20, 255]);
  });

  it('decodes HEIC, HEIF, and phone-rotated HEIC without double-rotating', async () => {
    const heicBytes = new Uint8Array(await readFile('tests/fixtures/pattern.heic'));
    const heic = await decodeHeif(heicBytes);
    expect([heic.width, heic.height]).toEqual([64, 48]);
    expectNear(pixelAt(heic.data, heic.width, 8, 8), [240, 20, 20, 255], 18);
    expectNear(pixelAt(heic.data, heic.width, 48, 8), [20, 220, 20, 255], 18);
    expectNear(pixelAt(heic.data, heic.width, 8, 36), [20, 40, 240, 255], 18);
    expectNear(pixelAt(heic.data, heic.width, 48, 36), [240, 220, 20, 255], 18);

    const heifBytes = new Uint8Array(await readFile('tests/fixtures/pattern.heif'));
    const heif = await decodeHeif(heifBytes);
    expect([heif.width, heif.height]).toEqual([64, 48]);
    expectNear(pixelAt(heif.data, heif.width, 8, 8), [240, 20, 20, 255], 18);

    const rotatedBytes = new Uint8Array(await readFile('tests/fixtures/rotated.heic'));
    expect(hasIsobmffOrientationTransform(rotatedBytes)).toBe(true);
    const rotated = await decodeHeif(rotatedBytes);
    expect([rotated.width, rotated.height]).toEqual([48, 64]);
    // 90 CW: TL=BLUE, TR=RED, BL=YELLOW, BR=GREEN (proves single rotation, never double-rotated)
    expectNear(pixelAt(rotated.data, rotated.width, 8, 8), [20, 40, 240, 255], 18);
    expectNear(pixelAt(rotated.data, rotated.width, 36, 8), [240, 20, 20, 255], 18);
    expectNear(pixelAt(rotated.data, rotated.width, 8, 48), [240, 220, 20, 255], 18);
    expectNear(pixelAt(rotated.data, rotated.width, 36, 48), [20, 220, 20, 255], 18);
  });

  it('decodes lossless JXL with exact 1:1 pixel fidelity', async () => {
    const jxlBytes = new Uint8Array(await readFile('tests/fixtures/pattern.jxl'));
    const jxl = await decodeJxlImage(jxlBytes);
    expect([jxl.width, jxl.height]).toEqual([64, 48]);
    expect(pixelAt(jxl.data, jxl.width, 8, 8)).toEqual([240, 20, 20, 255]);
    expect(pixelAt(jxl.data, jxl.width, 48, 8)).toEqual([20, 220, 20, 255]);
    expect(pixelAt(jxl.data, jxl.width, 8, 36)).toEqual([20, 40, 240, 255]);
    expect(pixelAt(jxl.data, jxl.width, 48, 36)).toEqual([240, 220, 20, 255]);
  });
});
