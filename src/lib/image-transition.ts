export interface CommittedImageUrls {
  a: string;
  b?: string;
}

export interface PendingImageUrls {
  a?: string;
  b?: string;
}

/**
 * Determines which slots must stage and decode a new image URL before committing
 * the visual update. Same-URL updates (pan, zoom, divider, alignment, label edits,
 * or removing image B to enter single-image mode) commit synchronously without staging.
 * If a previously committed image is no longer in `availableUrls` (replaced or removed
 * and its blob URL revoked), commit immediately with fresh keyed elements instead of
 * holding a revoked URL in the DOM.
 */
export function pendingImageUrls(
  committed: CommittedImageUrls,
  target: CommittedImageUrls,
  availableUrls?: ReadonlySet<string>,
): PendingImageUrls {
  const canHoldA = !availableUrls || availableUrls.has(committed.a);
  const canHoldB = !availableUrls || committed.b === undefined || availableUrls.has(committed.b);
  if (!canHoldA || !canHoldB) return { a: undefined, b: undefined };
  const a = target.a !== committed.a ? target.a : undefined;
  const b = target.b !== undefined && target.b !== committed.b ? target.b : undefined;
  return { a, b };
}

/**
 * Multi-pane generalization of `pendingImageUrls` for 1..=10 active slots.
 * Returns an array parallel to `target` where each entry is the URL that must be
 * staged and decoded before committing, or `undefined` if already decoded/unchanged.
 * If any previously committed URL was revoked (no longer in `availableUrls`),
 * commits synchronously without holding a revoked blob URL in the DOM.
 */
export function pendingSlotUrls(
  committed: readonly string[],
  target: readonly string[],
  availableUrls?: ReadonlySet<string>,
): Array<string | undefined> {
  if (availableUrls && committed.some((url) => !availableUrls.has(url))) {
    return target.map(() => undefined);
  }
  return target.map((url, index) => (url !== committed[index] ? url : undefined));
}

/**
 * Waits until an HTMLImageElement has finished fetching and decoding its bitmap.
 * Resolves to `true` when decoded pixels are ready, or `false` if loading/decoding failed.
 */
export function waitForDecodedImage(image: HTMLImageElement): Promise<boolean> {
  if (image.complete && image.naturalWidth === 0) return Promise.resolve(false);
  if (typeof image.decode === 'function') {
    return image
      .decode()
      .then(() => image.naturalWidth > 0)
      .catch(() => image.complete && image.naturalWidth > 0);
  }
  if (image.complete) return Promise.resolve(image.naturalWidth > 0);
  return new Promise<boolean>((resolve) => {
    const finish = (ok: boolean) => {
      image.removeEventListener('load', onLoad);
      image.removeEventListener('error', onError);
      resolve(ok);
    };
    const onLoad = () => finish(image.naturalWidth > 0);
    const onError = () => finish(false);
    image.addEventListener('load', onLoad, { once: true });
    image.addEventListener('error', onError, { once: true });
  });
}
