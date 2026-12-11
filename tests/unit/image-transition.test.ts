import { describe, expect, it, vi } from 'vitest';
import { pendingImageUrls, waitForDecodedImage } from '../../src/lib/image-transition';

describe('image transition staging helpers', () => {
  it('only stages slots whose image URL actually changed', () => {
    // Same URLs (pan, zoom, divider, alignment, label edit) commit synchronously without staging.
    expect(pendingImageUrls({ a: 'url-a', b: 'url-b' }, { a: 'url-a', b: 'url-b' })).toEqual({
      a: undefined,
      b: undefined,
    });

    // Switching Slot A stages only A.
    expect(pendingImageUrls({ a: 'url-a', b: 'url-b' }, { a: 'url-c', b: 'url-b' })).toEqual({
      a: 'url-c',
      b: undefined,
    });

    // Switching Slot B stages only B.
    expect(pendingImageUrls({ a: 'url-a', b: 'url-b' }, { a: 'url-a', b: 'url-c' })).toEqual({
      a: undefined,
      b: 'url-c',
    });

    // Swapping A <-> B stages both sides so neither old bitmap stretches into the other's box.
    expect(pendingImageUrls({ a: 'url-a', b: 'url-b' }, { a: 'url-b', b: 'url-a' })).toEqual({
      a: 'url-b',
      b: 'url-a',
    });

    // Removing Image B while keeping A requires no staging.
    expect(pendingImageUrls({ a: 'url-a', b: 'url-b' }, { a: 'url-a', b: undefined })).toEqual({
      a: undefined,
      b: undefined,
    });

    // Removing Image A promotes B into Slot A, staging B in Slot A.
    expect(pendingImageUrls({ a: 'url-a', b: 'url-b' }, { a: 'url-b', b: undefined })).toEqual({
      a: 'url-b',
      b: undefined,
    });

    // Adding a second image from single-image mode stages only B.
    expect(pendingImageUrls({ a: 'url-a', b: undefined }, { a: 'url-a', b: 'url-b' })).toEqual({
      a: undefined,
      b: 'url-b',
    });

    // Replacing/removing committed images (old URLs no longer in session / revoked) commits immediately.
    expect(
      pendingImageUrls(
        { a: 'blob:old-a', b: 'blob:old-b' },
        { a: 'blob:new-a', b: 'blob:new-b' },
        new Set(['blob:new-a', 'blob:new-b']),
      ),
    ).toEqual({ a: undefined, b: undefined });

    // Switching while previous committed images remain in session stages the new URL.
    expect(
      pendingImageUrls(
        { a: 'url-a', b: 'url-b' },
        { a: 'url-c', b: 'url-b' },
        new Set(['url-a', 'url-b', 'url-c']),
      ),
    ).toEqual({ a: 'url-c', b: undefined });
  });

  it('waits for decode() and resolves true only when pixels are available', async () => {
    let resolveDecode!: () => void;
    const mock = {
      complete: false,
      naturalWidth: 0,
      decode: vi.fn(
        () =>
          new Promise<void>((resolve) => {
            resolveDecode = () => {
              mock.complete = true;
              mock.naturalWidth = 1920;
              resolve();
            };
          }),
      ),
    };
    const img = mock as unknown as HTMLImageElement;

    const promise = waitForDecodedImage(img);
    expect(img.decode).toHaveBeenCalledTimes(1);
    resolveDecode();
    await expect(promise).resolves.toBe(true);
  });

  it('resolves false immediately for broken images and rejected decodes without pixels', async () => {
    const broken = {
      complete: true,
      naturalWidth: 0,
      decode: vi.fn(),
    } as unknown as HTMLImageElement;
    await expect(waitForDecodedImage(broken)).resolves.toBe(false);
    expect(broken.decode).not.toHaveBeenCalled();

    const rejected = {
      complete: false,
      naturalWidth: 0,
      decode: vi.fn(() => Promise.reject(new DOMException('Decode failed', 'EncodingError'))),
    } as unknown as HTMLImageElement;
    await expect(waitForDecodedImage(rejected)).resolves.toBe(false);

    const rejectedButLoaded = {
      complete: true,
      naturalWidth: 640,
      decode: vi.fn(() => Promise.reject(new DOMException('Decode warning', 'EncodingError'))),
    } as unknown as HTMLImageElement;
    await expect(waitForDecodedImage(rejectedButLoaded)).resolves.toBe(true);
  });

  it('falls back to load/error events when decode() is unavailable', async () => {
    const listeners = new Map<string, () => void>();
    const img = {
      complete: false,
      naturalWidth: 0,
      addEventListener: (event: string, fn: () => void) => listeners.set(event, fn),
      removeEventListener: (event: string) => listeners.delete(event),
    } as unknown as HTMLImageElement;

    const pending = waitForDecodedImage(img);
    (img as { naturalWidth: number }).naturalWidth = 800;
    listeners.get('load')?.();
    await expect(pending).resolves.toBe(true);

    const failImg = {
      complete: false,
      naturalWidth: 0,
      addEventListener: (event: string, fn: () => void) => listeners.set(event, fn),
      removeEventListener: (event: string) => listeners.delete(event),
    } as unknown as HTMLImageElement;
    const failed = waitForDecodedImage(failImg);
    listeners.get('error')?.();
    await expect(failed).resolves.toBe(false);
  });
});
