import { describe, expect, it } from 'vitest';
import { comparisonGeometry } from '../../src/lib/geometry';
import { selectImages } from '../../src/lib/alignment';
import {
  MAX_IMAGES,
  alignmentChoicesSchema,
  configSchema,
  emptyImageMetadata,
  localConfigSchema,
  type LocalImage,
} from '../../shared/model';

describe('comparison geometry', () => {
  const a = { width: 1200, height: 600 };
  const b = { width: 800, height: 1200 };
  it.each([
    ['original', 1, { width: 800, height: 1200 }, { width: 1200, height: 1200 }],
    ['width', 1.5, { width: 1200, height: 1800 }, { width: 1200, height: 1800 }],
    ['height', 0.5, { width: 400, height: 600 }, { width: 1200, height: 600 }],
  ] as const)(
    'computes %s relative scale, rectangle and union',
    (mode, relativeScale, alignedB, bounds) => {
      expect(comparisonGeometry(a, b, mode)).toEqual({ relativeScale, alignedB, bounds });
      const swapped = comparisonGeometry(b, a, mode);
      expect(swapped.relativeScale).toBeCloseTo(1 / relativeScale, 12);
    },
  );

  it('keeps equal sizes equivalent and matches either dimension at a common aspect ratio', () => {
    const small = { width: 400, height: 200 };
    for (const [first, second] of [
      [a, a],
      [a, small],
      [small, a],
    ]) {
      expect(comparisonGeometry(first, second, 'width')).toEqual(
        comparisonGeometry(first, second, 'height'),
      );
      expect(comparisonGeometry(first, second, 'width').alignedB).toEqual(first);
    }
  });

  it('keeps the legacy public manifest shape and accepts large centers and up to 10 image indices', () => {
    const config = {
      mode: 'split' as const,
      selected: [0, 9] as [number, number],
      divider: 0.5,
      view: { zoom: null, center: { x: 600, y: 600 } },
    };
    expect(MAX_IMAGES).toBe(10);
    expect(configSchema.parse(config)).toEqual(config);
    expect(configSchema.safeParse({ ...config, selected: [0, 10] }).success).toBe(false);
    expect(configSchema.parse({ ...config, alignment: 'width' }).alignment).toBe('width');
    expect(configSchema.safeParse({ ...config, alignment: 'stretch' }).success).toBe(false);
    expect(
      localConfigSchema.safeParse({
        ...config,
        view: { zoom: 1, center: { x: 8192, y: 134_217_728 } },
      }).success,
    ).toBe(true);
    expect(
      alignmentChoicesSchema.safeParse(
        Array.from({ length: 45 }, (_, i) => ({
          pair: [`a${i}`, `b${i}`],
          mode: 'original',
        })),
      ).success,
    ).toBe(true);
  });

  it('centers Fit view on the lone image for single-image sessions while preserving explicit zoom', () => {
    const solo: LocalImage = {
      id: 'solo',
      url: 'blob:solo',
      name: 'Solo.png',
      label: 'Solo',
      width: 1200,
      height: 600,
      size: 1024,
      type: 'image/png',
      metadata: emptyImageMetadata(),
    };
    const fitConfig = {
      mode: 'split' as const,
      selected: [0, 1] as [number, number],
      divider: 0.5,
      view: { zoom: null, center: { x: 0, y: 0 } },
    };
    expect(selectImages(fitConfig, [solo], [0, 0], [], true)).toEqual({
      ...fitConfig,
      selected: [0, 0],
      view: { zoom: null, center: { x: 600, y: 300 } },
    });
    const zoomedConfig = {
      ...fitConfig,
      view: { zoom: 2, center: { x: 100, y: 200 } },
    };
    expect(selectImages(zoomedConfig, [solo], [0, 0], [], true)).toEqual({
      ...zoomedConfig,
      selected: [0, 0],
    });
  });
});
