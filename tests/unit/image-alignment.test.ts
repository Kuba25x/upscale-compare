import { describe, expect, it } from 'vitest';
import {
  comparisonGeometry,
  originFor,
  panBy,
  pinchAt,
  scaleFor,
  type Size,
} from '../../src/lib/geometry';
import { selectImages } from '../../src/lib/alignment';
import {
  MAX_IMAGES,
  MAX_ZOOM,
  MIN_ZOOM,
  alignmentChoicesSchema,
  configSchema,
  emptyImageMetadata,
  localConfigSchema,
  type AlignmentChoices,
  type AlignmentMode,
  type Config,
  type LocalImage,
} from '../../shared/model';

const makeImage = (id: string, width: number, height: number): LocalImage => ({
  id,
  url: `blob:${id}`,
  name: `${id}.png`,
  label: id,
  width,
  height,
  size: 1024,
  type: 'image/png',
  metadata: emptyImageMetadata(),
});

const panelSizeFor = (stage: Size, mode: Config['mode']): Size => ({
  width: mode === 'side' ? (stage.width - 1) / 2 : stage.width,
  height: stage.height,
});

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
    const solo = makeImage('solo', 1200, 600);
    const fitConfig: Config = {
      mode: 'split',
      selected: [0, 1],
      divider: 0.5,
      view: { zoom: null, center: { x: 0, y: 0 } },
    };
    expect(selectImages(fitConfig, [solo], [0, 0], [], true)).toEqual({
      ...fitConfig,
      selected: [0, 0],
      view: { zoom: null, center: { x: 600, y: 300 } },
    });
    const zoomedConfig: Config = {
      ...fitConfig,
      view: { zoom: 2, center: { x: 100, y: 200 } },
    };
    expect(selectImages(zoomedConfig, [solo], [0, 0], [], true)).toEqual({
      ...zoomedConfig,
      selected: [0, 0],
    });
  });

  it('preserves visual size and normalized framing when switching Image A between 1440p and 5K in Split and Side-by-Side', () => {
    const stage = { width: 1920, height: 1080 };
    const dpr = 1.25;
    const images = [
      makeImage('a1440', 2560, 1440),
      makeImage('b1440', 2560, 1440),
      makeImage('c5k', 5120, 2880),
    ];
    const targetU = 0.72;
    const targetV = 0.31;

    for (const compareMode of ['split', 'side'] as const) {
      for (const alignment of ['width', 'height', 'original'] as const satisfies AlignmentMode[]) {
        const choices: AlignmentChoices = [{ pair: ['a1440', 'b1440'], mode: alignment }];
        const beforeConfig: Config = {
          mode: compareMode,
          selected: [0, 1],
          divider: 0.5,
          view: { zoom: 2.0, center: { x: 2560 * targetU, y: 1440 * targetV } },
        };
        const panel = panelSizeFor(stage, compareMode);
        const geomBefore = comparisonGeometry(images[0], images[1], alignment);
        const scaleBefore = scaleFor(beforeConfig.view, panel, geomBefore.bounds, dpr);
        const visualWidthABefore = images[0].width * scaleBefore;
        const visualWidthBBefore = geomBefore.alignedB.width * scaleBefore;

        // Switch Slot A from 1440p (0) to 5K (2).
        const afterConfig = selectImages(beforeConfig, images, [2, 1], choices, true);
        expect(afterConfig.selected).toEqual([2, 1]);
        expect(afterConfig.view.zoom).toBeCloseTo(1.0, 9);
        expect(afterConfig.view.center.x / 5120).toBeCloseTo(targetU, 9);
        expect(afterConfig.view.center.y / 2880).toBeCloseTo(targetV, 9);

        const geomAfter = comparisonGeometry(images[2], images[1], alignment);
        const scaleAfter = scaleFor(afterConfig.view, panel, geomAfter.bounds, dpr);
        const originAfter = originFor(afterConfig.view, panel, scaleAfter, dpr);

        // Image A keeps the exact same on-screen visual width and panel-center normalized sample.
        expect(images[2].width * scaleAfter).toBeCloseTo(visualWidthABefore, 6);
        const sampledAX = (panel.width / 2 - originAfter.x) / scaleAfter;
        const sampledAY = (panel.height / 2 - originAfter.y) / scaleAfter;
        expect(sampledAX / 5120).toBeCloseTo(targetU, 3);
        expect(sampledAY / 2880).toBeCloseTo(targetV, 3);

        // Under Match Width / Match Height, Image B stays stationary at the exact same visual size.
        if (alignment !== 'original') {
          expect(geomAfter.alignedB.width * scaleAfter).toBeCloseTo(visualWidthBBefore, 6);
          const sampledBX =
            (panel.width / 2 - originAfter.x) / (scaleAfter * geomAfter.relativeScale);
          const sampledBY =
            (panel.height / 2 - originAfter.y) / (scaleAfter * geomAfter.relativeScale);
          expect(sampledBX / 2560).toBeCloseTo(targetU, 3);
          expect(sampledBY / 1440).toBeCloseTo(targetV, 3);
        }

        // Switching Image A back from 5K -> 1440p restores 200% and original pixel center.
        const restored = selectImages(afterConfig, images, [0, 1], choices, true);
        expect(restored.view.zoom).toBeCloseTo(2.0, 9);
        expect(restored.view.center.x).toBeCloseTo(2560 * targetU, 9);
        expect(restored.view.center.y).toBeCloseTo(1440 * targetV, 9);
      }
    }
  });

  it('preserves visual size and recalculates zoom when swapping 1080p <-> 4K across alignment modes, Fit, and zoom bounds', () => {
    const stage = { width: 1920, height: 1080 };
    const dpr = 1;
    const images = [makeImage('fhd', 1920, 1080), makeImage('uhd', 3840, 2160)];

    // 1) Match Width & Match Height in Split and Side-by-Side.
    for (const alignment of ['width', 'height'] as const) {
      const choices: AlignmentChoices = [{ pair: ['fhd', 'uhd'], mode: alignment }];
      for (const compareMode of ['split', 'side'] as const) {
        const before: Config = {
          mode: compareMode,
          selected: [0, 1],
          divider: 0.5,
          view: { zoom: 1.0, center: { x: 600, y: 350 } },
        };
        const panel = panelSizeFor(stage, compareMode);
        const g0 = comparisonGeometry(images[0], images[1], alignment);
        const s0 = scaleFor(before.view, panel, g0.bounds, dpr);
        const origin0 = originFor(before.view, panel, s0, dpr);
        const fhdWidthBefore = images[0].width * s0;
        const uhdWidthBefore = g0.alignedB.width * s0;

        const swapped = selectImages(before, images, [1, 0], choices, false);
        expect(swapped.selected).toEqual([1, 0]);
        expect(swapped.view.zoom).toBeCloseTo(0.5, 9);
        expect(swapped.view.center.x).toBeCloseTo(1200, 9);
        expect(swapped.view.center.y).toBeCloseTo(700, 9);

        const g1 = comparisonGeometry(images[1], images[0], alignment);
        const s1 = scaleFor(swapped.view, panel, g1.bounds, dpr);
        const origin1 = originFor(swapped.view, panel, s1, dpr);
        expect(images[1].width * s1).toBeCloseTo(uhdWidthBefore, 6);
        expect(g1.alignedB.width * s1).toBeCloseTo(fhdWidthBefore, 6);
        expect(Math.abs(origin1.x - origin0.x)).toBeLessThanOrEqual(0.5 + 1e-6);
        expect(Math.abs(origin1.y - origin0.y)).toBeLessThanOrEqual(0.5 + 1e-6);

        // Swapping back returns cleanly to 100% and (600, 350).
        const back = selectImages(swapped, images, [0, 1], choices, false);
        expect(back.view.zoom).toBeCloseTo(1.0, 9);
        expect(back.view.center.x).toBeCloseTo(600, 9);
        expect(back.view.center.y).toBeCloseTo(350, 9);
      }
    }

    // 2) Original Size: Swap keeps zoom (100%) and center unchanged.
    const origBefore: Config = {
      mode: 'split',
      selected: [0, 1],
      divider: 0.5,
      view: { zoom: 1.0, center: { x: 600, y: 350 } },
    };
    const origSwapped = selectImages(
      origBefore,
      images,
      [1, 0],
      [{ pair: ['fhd', 'uhd'], mode: 'original' }],
      false,
    );
    expect(origSwapped.selected).toEqual([1, 0]);
    expect(origSwapped.view).toEqual({ zoom: 1.0, center: { x: 600, y: 350 } });

    // 3) Zoom clamping at MAX_ZOOM and MIN_ZOOM preserves normalized center cleanly.
    const widthChoices: AlignmentChoices = [{ pair: ['fhd', 'uhd'], mode: 'width' }];
    const highZoom: Config = {
      mode: 'split',
      selected: [1, 0],
      divider: 0.5,
      view: { zoom: 12.0, center: { x: 3840 * 0.25, y: 2160 * 0.75 } },
    };
    const clampedHigh = selectImages(highZoom, images, [0, 1], widthChoices, false);
    expect(clampedHigh.view.zoom).toBe(MAX_ZOOM);
    expect(clampedHigh.view.center.x / 1920).toBeCloseTo(0.25, 9);
    expect(clampedHigh.view.center.y / 1080).toBeCloseTo(0.75, 9);

    const lowZoom: Config = {
      ...clampedHigh,
      view: { zoom: MIN_ZOOM, center: clampedHigh.view.center },
    };
    const clampedLow = selectImages(lowZoom, images, [1, 0], widthChoices, false);
    expect(clampedLow.view.zoom).toBe(MIN_ZOOM);
    expect(clampedLow.view.center.x / 3840).toBeCloseTo(0.25, 9);
    expect(clampedLow.view.center.y / 2160).toBeCloseTo(0.75, 9);

    // 4) Fit mode stays Fit without unintended jumps on Swap.
    const fitBefore: Config = {
      mode: 'split',
      selected: [0, 1],
      divider: 0.5,
      view: { zoom: null, center: { x: 960, y: 540 } },
    };
    const fitSwapped = selectImages(fitBefore, images, [1, 0], widthChoices, false);
    expect(fitSwapped.view).toEqual({ zoom: null, center: { x: 1920, y: 1080 } });
  });

  it('preserves framing across Image B resolution switches, anchor replacement, and touch pinch/pan', () => {
    const images = [
      makeImage('a1440', 2560, 1440),
      makeImage('b1440', 2560, 1440),
      makeImage('c5k', 5120, 2880),
    ];
    const choices: AlignmentChoices = [{ pair: ['a1440', 'c5k'], mode: 'width' }];
    const panel = { width: 390, height: 600 };
    const dpr = 2;

    // Simulate mobile pinch + pan, then switch Image B to 5K and swap A <-> B.
    let view = { zoom: null as number | null, center: { x: 1280, y: 720 } };
    const fitScale = scaleFor(view, panel, images[0], dpr);
    view = pinchAt(view, fitScale, 2.0, { x: 30, y: -20 }, { x: 10, y: 15 }, dpr, panel, {
      x: 0,
      y: 0,
    });
    const pinchScale = scaleFor(view, panel, images[0], dpr);
    view = panBy(view, { x: -45, y: 30 }, pinchScale);
    const normU = view.center.x / 2560;
    const normV = view.center.y / 1440;

    // Switch Image B (1440p -> 5K): Image A unchanged so view stays exact.
    const afterSwitchB = selectImages(
      { mode: 'split', selected: [0, 1], divider: 0.5, view },
      images,
      [0, 2],
      choices,
      true,
    );
    expect(afterSwitchB.view).toEqual(view);

    // Swap A (1440p) <-> B (5K): zoom halves, normalized center preserved.
    const afterSwap = selectImages(afterSwitchB, images, [2, 0], choices, false);
    expect(afterSwap.view.zoom).toBeCloseTo((view.zoom as number) / 2, 9);
    expect(afterSwap.view.center.x / 5120).toBeCloseTo(normU, 9);
    expect(afterSwap.view.center.y / 2880).toBeCloseTo(normV, 9);

    // Explicit oldA anchor when replacing Image A in-place with a 5K image.
    const replaced = selectImages(
      { mode: 'split', selected: [0, 1], divider: 0.5, view },
      [images[2], images[1]],
      [0, 1],
      choices,
      true,
      true,
      images[0],
    );
    expect(replaced.view.zoom).toBeCloseTo((view.zoom as number) / 2, 9);
    expect(replaced.view.center.x / 5120).toBeCloseTo(normU, 9);
    expect(replaced.view.center.y / 2880).toBeCloseTo(normV, 9);
  });
});
