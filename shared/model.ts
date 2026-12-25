import { z } from 'zod';

export const MAX_IMAGES = 10;
export const MIN_SIDE_PANES = 2;
export const MAX_SIDE_PANES = MAX_IMAGES;
export const SLOT_LABELS = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J'] as const;
export type SlotLabel = (typeof SLOT_LABELS)[number];
export const slotLabel = (slot: number): string => SLOT_LABELS[slot] ?? '?';
export const MAX_FILE_BYTES = 20 * 1024 * 1024;
export const MAX_DIMENSION = 16384;
export const MAX_PIXELS = 36_000_000;
export const MIN_ZOOM = 0.025;
export const MAX_ZOOM = 16;
export const SUPPORTED_IMAGE_MIME_TYPES = [
  'image/png',
  'image/jpeg',
  'image/webp',
  'image/avif',
  'image/bmp',
  'image/tiff',
  'image/heic',
  'image/heif',
  'image/jxl',
] as const;
export type SupportedImageMime = (typeof SUPPORTED_IMAGE_MIME_TYPES)[number];
export const SUPPORTED_IMAGE_FORMAT_NAMES = [
  'PNG',
  'JPEG',
  'WebP',
  'AVIF',
  'BMP',
  'TIFF',
  'HEIC',
  'HEIF',
  'JXL',
] as const;
export const textField = (max: number) =>
  z
    .string()
    .trim()
    .max(max)
    .refine(
      (value) => !/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/.test(value),
      'Control characters are not allowed.',
    );
export const imageMetadataSchema = z
  .object({
    technology: textField(80).default(''),
    input: textField(80).default(''),
    preset: textField(80).default(''),
    renderingResolution: textField(80).default(''),
  })
  .strict();
export const metadataSchema = z
  .object({
    game: textField(120).default(''),
    gpu: textField(160).default(''),
    settings: textField(2000).default(''),
    description: textField(2000).default(''),
  })
  .strict();
export const viewSchema = z
  .object({
    zoom: z.number().min(MIN_ZOOM).max(MAX_ZOOM).nullable(),
    center: z
      .object({ x: z.number().min(-100000).max(100000), y: z.number().min(-100000).max(100000) })
      .strict(),
  })
  .strict();
export const alignmentModeSchema = z.enum(['original', 'width', 'height']);
export type AlignmentMode = z.infer<typeof alignmentModeSchema>;
export const configSchema = z
  .object({
    mode: z.enum(['split', 'side']),
    selected: z.tuple([
      z
        .number()
        .int()
        .min(0)
        .max(MAX_IMAGES - 1),
      z
        .number()
        .int()
        .min(0)
        .max(MAX_IMAGES - 1),
    ]),
    divider: z.number().min(0).max(1),
    view: viewSchema,
    alignment: alignmentModeSchema.optional(),
  })
  .strict();
// Local views can pan through proportionally scaled images larger than the public view bounds,
// and desktop Side-by-Side sessions can persist 2–10 active panes without changing public manifests.
export const localConfigSchema = configSchema.omit({ alignment: true }).extend({
  view: viewSchema.extend({ center: z.object({ x: z.number(), y: z.number() }).strict() }),
  sidePanes: z.number().int().min(MIN_SIDE_PANES).max(MAX_SIDE_PANES).optional(),
  extraSelected: z
    .array(
      z
        .number()
        .int()
        .min(0)
        .max(MAX_IMAGES - 1),
    )
    .max(MAX_SIDE_PANES - MIN_SIDE_PANES)
    .optional(),
});
export const alignmentChoicesSchema = z
  .array(z.object({ pair: z.tuple([z.string(), z.string()]), mode: alignmentModeSchema }).strict())
  .max((MAX_IMAGES * (MAX_IMAGES - 1)) / 2);
export type AlignmentChoices = z.infer<typeof alignmentChoicesSchema>;
export const manifestSchema = z
  .object({
    metadata: metadataSchema,
    config: configSchema,
    images: z
      .array(z.object({ label: textField(120).min(1), metadata: imageMetadataSchema }).strict())
      .min(2)
      .max(MAX_IMAGES),
  })
  .strict()
  .superRefine((value, ctx) => {
    if (
      value.config.selected.some((index) => index >= value.images.length) ||
      value.config.selected[0] === value.config.selected[1]
    ) {
      ctx.addIssue({
        code: 'custom',
        message: 'Select two different uploaded images.',
        path: ['config', 'selected'],
      });
    }
  });

export type ImageMetadata = z.infer<typeof imageMetadataSchema>;
export type Metadata = z.infer<typeof metadataSchema>;
export type View = z.infer<typeof viewSchema>;
export type Config = z.infer<typeof configSchema>;
export type LocalConfig = z.infer<typeof localConfigSchema>;
export type Manifest = z.infer<typeof manifestSchema>;
export interface StoredImage {
  label: string;
  metadata: ImageMetadata;
  width: number;
  height: number;
  size: number;
  type: string;
  name: string;
}
export interface PublicComparison {
  id: string;
  createdAt: string;
  metadata: Metadata;
  config: Config;
  images: StoredImage[];
}
export interface LocalImage extends StoredImage {
  id?: string;
  url: string;
  file?: File;
}
export const emptyMetadata = (): Metadata => ({ game: '', gpu: '', settings: '', description: '' });
export const emptyImageMetadata = (): ImageMetadata => ({
  technology: '',
  input: '',
  preset: '',
  renderingResolution: '',
});
