import UTIF from 'utif2';
import {
  applyExifOrientation,
  validateImageDimensions,
  type DecodedRgbaImage,
} from '../image-formats';

function tagNumber(ifd: UTIF.IFD, tag: string): number {
  const value = ifd[tag];
  if (Array.isArray(value) && typeof value[0] === 'number') return value[0];
  return 0;
}

/**
 * Lazily-loaded TIFF decoder using `utif2`.
 * Validates dimensions before pixel allocation and applies TIFF/EXIF orientation tag 274.
 */
export async function decodeTiff(bytes: Uint8Array): Promise<DecodedRgbaImage> {
  const buffer = new ArrayBuffer(bytes.byteLength);
  new Uint8Array(buffer).set(bytes);
  const ifds = UTIF.decode(buffer);
  if (!ifds.length) throw new Error('TIFF file contains no image directories.');

  // Prefer the first full-resolution image IFD (NewSubfileType bit 0 === 0).
  const candidate =
    ifds.find((ifd) => {
      const subfileType = tagNumber(ifd, 't254');
      const w = tagNumber(ifd, 't256');
      const h = tagNumber(ifd, 't257');
      return (subfileType & 1) === 0 && w > 0 && h > 0;
    }) ?? ifds[0];

  const headerW = tagNumber(candidate, 't256');
  const headerH = tagNumber(candidate, 't257');
  if (headerW > 0 && headerH > 0) {
    validateImageDimensions(headerW, headerH);
  }

  UTIF.decodeImage(buffer, candidate);
  const width = candidate.width;
  const height = candidate.height;
  validateImageDimensions(width, height);

  const rgba = UTIF.toRGBA8(candidate);
  if (rgba.length !== width * height * 4) {
    throw new Error('TIFF pixel buffer size mismatch.');
  }

  const orientation = tagNumber(candidate, 't274') || 1;
  const clamped = new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength);
  const oriented = applyExifOrientation(clamped, width, height, orientation);
  validateImageDimensions(oriented.width, oriented.height);
  return oriented;
}
