import { Capacitor, registerPlugin } from '@capacitor/core';
import { z } from 'zod';
import {
  MAX_IMAGES,
  SUPPORTED_IMAGE_MIME_TYPES,
  alignmentChoicesSchema,
  emptyImageMetadata,
  localConfigSchema,
  metadataSchema,
  imageMetadataSchema,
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
import { normalizeSideSlots } from './alignment';
import { requiresLazyDecoder } from './image-formats';
import { createDisplayUrlFromRemoteBytes, supportsNativeAvif } from './images';

const originalSchema = z
  .object({
    id: z.string().uuid(),
    name: z.string(),
    type: z.enum(SUPPORTED_IMAGE_MIME_TYPES),
    width: z.number().int().positive().max(16384),
    height: z.number().int().positive().max(16384),
    size: z
      .number()
      .int()
      .positive()
      .max(256 * 1024 * 1024),
    sha256: z.string().regex(/^[a-f0-9]{64}$/),
  })
  .refine((image) => image.width * image.height <= 36_000_000);
const imageSchema = originalSchema.and(
  z.object({ label: z.string().max(120), metadata: imageMetadataSchema }),
);
const sessionSchema = z
  .object({
    images: z.array(imageSchema).max(MAX_IMAGES),
    metadata: metadataSchema,
    config: localConfigSchema,
    alignmentChoices: alignmentChoicesSchema.optional(),
  })
  .refine(
    (s) =>
      s.images.length === 0 ||
      (s.images.length === 1
        ? s.config.selected[0] === 0 && s.config.selected[1] === 0
        : s.config.selected.every((i) => i < s.images.length) &&
          s.config.selected[0] !== s.config.selected[1]),
  );
export type AndroidSession = z.infer<typeof sessionSchema>;
type Original = z.infer<typeof originalSchema>;
export type AndroidImage = LocalImage & Original;
export type AndroidImageSource = 'photos' | 'files';
const Originals = registerPlugin<{
  pick(options: {
    limit: number;
    minimum: number;
    source: AndroidImageSource;
  }): Promise<{ images: Original[] }>;
  restore(): Promise<{ session: unknown; paths: Record<string, string> }>;
  paths(options: { ids: string[] }): Promise<{ paths: Record<string, string> }>;
  thumbnail(options: { id: string }): Promise<{ dataUrl?: string }>;
  save(options: { session: AndroidSession; draftId?: string }): Promise<{ warning?: string }>;
  discard(options: { ids: string[] }): Promise<void>;
}>('Originals');

async function tryExtractEmbeddedMetadataFromUrl(
  url: string,
  mime: SupportedImageMime,
): Promise<EmbeddedImageMetadata | null> {
  if (!supportsEmbeddedMetadata(mime) || typeof fetch !== 'function') return null;
  try {
    const response = await fetch(url);
    if (!response.ok) return null;
    const bytes = new Uint8Array(await response.arrayBuffer());
    return extractEmbeddedMetadataFromBytes(mime, bytes);
  } catch {
    return null;
  }
}

async function materialize(
  image: z.infer<typeof imageSchema>,
  paths: Record<string, string>,
): Promise<AndroidImage> {
  if (!paths[image.id])
    throw new Error('A stored original is unavailable. Import the images again.');
  const nativeUrl = Capacitor.convertFileSrc(paths[image.id]);
  const needsDecode =
    requiresLazyDecoder(image.type) ||
    (image.type === 'image/avif' && !(await supportsNativeAvif()));
  if (!needsDecode) return { ...image, url: nativeUrl };
  const decoded = await createDisplayUrlFromRemoteBytes(nativeUrl, image.type);
  return { ...image, url: decoded.url, width: decoded.width, height: decoded.height };
}
export async function pickOriginals(
  limit: number,
  minimum = 1,
  source: AndroidImageSource = 'photos',
): Promise<AndroidImage[]> {
  const { images } = await Originals.pick({ limit, minimum, source });
  if (!images.length) return [];
  const materialized: AndroidImage[] = [];
  try {
    if (images.length < minimum || images.length > limit) {
      const range =
        minimum === limit
          ? `${limit} ${limit === 1 ? 'image' : 'images'}`
          : minimum === 1
            ? `up to ${limit} images`
            : `${minimum}–${limit} images`;
      throw new Error(`Select ${range}. Your current comparison has not changed.`);
    }
    const checked = images.map((image) => originalSchema.parse(image));
    const { paths } = await Originals.paths({ ids: checked.map((i) => i.id) });
    for (const item of checked) {
      const defaultLabel = item.name.replace(/\.[^.]+$/, '').slice(0, 120) || 'Screenshot';
      const entry = await materialize(
        {
          ...item,
          label: defaultLabel,
          metadata: emptyImageMetadata(),
        },
        paths,
      );
      const embedded = await tryExtractEmbeddedMetadataFromUrl(entry.url, item.type);
      if (embedded) {
        entry.label = embedded.label || defaultLabel;
        entry.metadata = embeddedToImageMetadata(embedded);
        attachEmbeddedSessionMetadata(entry, embeddedToSessionMetadata(embedded));
      }
      materialized.push(entry);
    }
    return materialized;
  } catch (error) {
    for (const item of materialized) {
      if (item.url.startsWith('blob:')) URL.revokeObjectURL(item.url);
    }
    await Originals.discard({ ids: images.map((i) => i.id) });
    throw error;
  }
}
let restorePromise: ReturnType<typeof restoreOnce> | undefined;
async function restoreOnce() {
  const { session, paths } = await Originals.restore();
  if (session === null) return null;
  const checked = sessionSchema.parse(session);
  const restored: AndroidImage[] = [];
  try {
    for (const item of checked.images) {
      restored.push(await materialize(item, paths));
    }
    return {
      ...checked,
      config: normalizeSideSlots(checked.config, checked.images.length),
      images: restored,
    };
  } catch (error) {
    for (const item of restored) {
      if (item.url.startsWith('blob:')) URL.revokeObjectURL(item.url);
    }
    throw error;
  }
}
export const restoreAndroidSession = () => (restorePromise ??= restoreOnce());
export async function loadAndroidThumbnail(id: string): Promise<string | undefined> {
  const result = await Originals.thumbnail({ id });
  return result.dataUrl;
}
export async function saveAndroidSession(
  session: {
    images: LocalImage[];
    config: AndroidSession['config'];
    metadata: AndroidSession['metadata'];
    alignmentChoices?: AndroidSession['alignmentChoices'];
  },
  draft?: LocalImage,
) {
  return Originals.save({
    session: sessionSchema.parse(session),
    ...(draft && { draftId: imageSchema.parse(draft).id }),
  });
}
export async function discardOriginals(images: LocalImage[]) {
  await Originals.discard({ ids: images.map((i) => (i as AndroidImage).id) });
}
