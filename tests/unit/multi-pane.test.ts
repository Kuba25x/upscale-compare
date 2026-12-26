import { describe, expect, it } from 'vitest';
import {
  MAX_SIDE_PANES,
  MIN_SIDE_PANES,
  SLOT_LABELS,
  emptyImageMetadata,
  emptyMetadata,
  localConfigSchema,
  manifestSchema,
  slotLabel,
  type AlignmentChoices,
  type LocalConfig,
  type LocalImage,
} from '../../shared/model';
import {
  activePaneCountFor,
  activeSlotsFor,
  changeAlignmentMulti,
  firstMismatchedActiveSlot,
  normalizeSideSlots,
  removeImagesConfig,
  replaceOneImageConfig,
  selectMultiPaneSlot,
  setSidePanesConfig,
} from '../../src/lib/alignment';
import {
  multiPaneGeometry,
  panelSizeForPanes,
  sidePaneIndexAtX,
  sidePaneOffsetX,
} from '../../src/lib/geometry';
import { pendingSlotUrls } from '../../src/lib/image-transition';
import { DESKTOP_MULTI_PANE_MIN_WIDTH, desktopMultiPaneLayout } from '../../src/lib/web-viewport';

function makeImage(index: number, width = 1920, height = 1080): LocalImage {
  return {
    id: `img-${index}`,
    name: `shot-${index}.png`,
    label: `Shot ${index}`,
    type: 'image/png',
    size: 1024 * (index + 1),
    width,
    height,
    url: `blob:shot-${index}`,
    metadata: emptyImageMetadata(),
  };
}

const baseConfig = (overrides: Partial<LocalConfig> = {}): LocalConfig => ({
  mode: 'side',
  selected: [0, 1],
  divider: 0.5,
  view: { zoom: null, center: { x: 960, y: 540 } },
  ...overrides,
});

describe('multi-pane model and schemas', () => {
  it('defines A–J slot labels for 2–10 panes', () => {
    expect(MIN_SIDE_PANES).toBe(2);
    expect(MAX_SIDE_PANES).toBe(10);
    expect(SLOT_LABELS).toEqual(['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J']);
    expect(slotLabel(0)).toBe('A');
    expect(slotLabel(9)).toBe('J');
    expect(slotLabel(10)).toBe('?');
  });

  it('persists optional sidePanes and extraSelected in localConfigSchema while keeping manifestSchema strict', () => {
    const local = {
      ...baseConfig({ sidePanes: 4, extraSelected: [2, 3] }),
    };
    expect(localConfigSchema.safeParse(local).success).toBe(true);
    expect(localConfigSchema.safeParse(baseConfig()).success).toBe(true);
    expect(localConfigSchema.safeParse(baseConfig({ sidePanes: 11 })).success).toBe(false);

    const manifestWithLocal = {
      metadata: emptyMetadata(),
      images: [0, 1, 2, 3].map((i) => ({ label: `Shot ${i}`, metadata: emptyImageMetadata() })),
      config: local,
    };
    expect(manifestSchema.safeParse(manifestWithLocal).success).toBe(false);
  });
});

describe('multi-pane geometry', () => {
  it('computes equal single-row panel widths accounting for N-1 1px dividers', () => {
    const stage = { width: 1009, height: 600 };
    expect(panelSizeForPanes(stage, false, 4)).toEqual(stage);
    expect(panelSizeForPanes(stage, true, 2)).toEqual({ width: 504, height: 600 });
    expect(panelSizeForPanes(stage, true, 10)).toEqual({ width: 100, height: 600 });

    expect(sidePaneOffsetX(0, 100)).toBe(0);
    expect(sidePaneOffsetX(1, 100)).toBe(101);
    expect(sidePaneOffsetX(9, 100)).toBe(909);

    expect(sidePaneIndexAtX(0, 100, 10)).toBe(0);
    expect(sidePaneIndexAtX(100, 100, 10)).toBe(0);
    expect(sidePaneIndexAtX(101, 100, 10)).toBe(1);
    expect(sidePaneIndexAtX(950, 100, 10)).toBe(9);
    expect(sidePaneIndexAtX(-20, 100, 10)).toBe(0);
  });

  it('uses Slot A as reference baseline in Match Width, Match Height, and Original Size', () => {
    const sizes = [
      { width: 2000, height: 1000 }, // A
      { width: 1000, height: 500 }, // B (0.5x)
      { width: 4000, height: 1000 }, // C (2x width, 1x height)
    ];

    const orig = multiPaneGeometry(sizes, 'original');
    expect(orig.relativeScales).toEqual([1, 1, 1]);
    expect(orig.bounds).toEqual({ width: 4000, height: 1000 });

    const matchW = multiPaneGeometry(sizes, 'width');
    expect(matchW.relativeScales).toEqual([1, 2, 0.5]);
    expect(matchW.alignedSizes).toEqual([
      { width: 2000, height: 1000 },
      { width: 2000, height: 1000 },
      { width: 2000, height: 500 },
    ]);
    expect(matchW.bounds).toEqual({ width: 2000, height: 1000 });

    const matchH = multiPaneGeometry(sizes, 'height');
    expect(matchH.relativeScales).toEqual([1, 2, 1]);
    expect(matchH.alignedSizes).toEqual([
      { width: 2000, height: 1000 },
      { width: 2000, height: 1000 },
      { width: 4000, height: 1000 },
    ]);
    expect(matchH.bounds).toEqual({ width: 4000, height: 1000 });
  });
});

describe('multi-pane slot management, duplicate prevention, and clamping', () => {
  it('gates active pane count strictly to desktop Side-by-Side', () => {
    const config = baseConfig({ sidePanes: 4, extraSelected: [2, 3] });
    expect(activePaneCountFor(config, 5, true)).toBe(4);
    expect(activePaneCountFor(config, 5, false)).toBe(2);
    expect(activePaneCountFor({ ...config, mode: 'split' }, 5, true)).toBe(2);
    expect(activeSlotsFor(config, 5, true)).toEqual([0, 1, 2, 3]);
    expect(activeSlotsFor(config, 5, false)).toEqual([0, 1]);
  });

  it('auto-populates newly added slots with distinct undisplayed images in loaded order', () => {
    const images = [0, 1, 2, 3, 4].map((i) => makeImage(i));
    const start = baseConfig({ selected: [2, 0] });
    const expanded = setSidePanesConfig(start, images, 4, []);
    expect(expanded.sidePanes).toBe(4);
    expect(activeSlotsFor(expanded, images.length, true)).toEqual([2, 0, 1, 3]);
  });

  it('swaps slots automatically to prevent duplicate active panes', () => {
    const images = [0, 1, 2, 3, 4].map((i) => makeImage(i));
    const config = baseConfig({ selected: [0, 1], sidePanes: 4, extraSelected: [2, 3] });

    // Selecting image 2 (currently in Slot C) inside Slot A swaps A and C.
    const swapped = selectMultiPaneSlot(config, images, 0, 2, [], true);
    expect(activeSlotsFor(swapped, images.length, true)).toEqual([2, 1, 0, 3]);

    // Selecting image 4 (not currently active) inside Slot D replaces only Slot D.
    const replaced = selectMultiPaneSlot(swapped, images, 3, 4, [], true);
    expect(activeSlotsFor(replaced, images.length, true)).toEqual([2, 1, 0, 4]);
  });

  it('preserves visual zoom and framing when Slot A changes resolution in Match Width', () => {
    const images = [
      makeImage(0, 1920, 1080),
      makeImage(1, 3840, 2160),
      makeImage(2, 1280, 720),
      makeImage(3, 2560, 1440),
    ];
    const choices: AlignmentChoices = [{ pair: ['img-0', 'img-1'], mode: 'width' }];
    const config = baseConfig({
      selected: [0, 1],
      sidePanes: 4,
      extraSelected: [2, 3],
      view: { zoom: 2, center: { x: 960, y: 540 } },
    });

    // Swap Slot A (1920px) with Slot B (3840px): zoom halves and center doubles to keep framing identical.
    const next = selectMultiPaneSlot(config, images, 0, 1, choices, true);
    expect(activeSlotsFor(next, images.length, true)).toEqual([1, 0, 2, 3]);
    expect(next.view.zoom).toBeCloseTo(1, 6);
    expect(next.view.center.x).toBeCloseTo(1920, 6);
    expect(next.view.center.y).toBeCloseTo(1080, 6);
  });

  it('clamps pane count on image deletion and transitions cleanly down to 1 and 0 images', () => {
    const images = [0, 1, 2, 3].map((i) => makeImage(i));
    const initial = baseConfig({ mode: 'split', selected: [0, 1] });
    const fourPane = baseConfig({ selected: [0, 1], sidePanes: 4, extraSelected: [2, 3] });

    // Remove image 1 (Slot B) -> 3 remaining images, clamps to 3 panes with surviving A and C preserved.
    const threeImages = [images[0], images[2], images[3]];
    const after3 = removeImagesConfig(fourPane, images, threeImages, [], initial);
    expect(after3.sidePanes).toBe(3);
    expect(activeSlotsFor(after3, threeImages.length, true)).toEqual([0, 2, 1]);

    // Remove down to 2 images -> clears multi-pane fields cleanly.
    const twoImages = [images[0], images[2]];
    const after2 = removeImagesConfig(after3, threeImages, twoImages, [], initial);
    expect(after2.sidePanes).toBeUndefined();
    expect(after2.extraSelected).toBeUndefined();
    expect(after2.selected).toEqual([0, 1]);

    // Remove down to 1 image -> [0, 0].
    const oneImage = [images[0]];
    const after1 = removeImagesConfig(after2, twoImages, oneImage, [], initial);
    expect(after1.selected).toEqual([0, 0]);

    // Remove down to 0 images -> initialConfig.
    const after0 = removeImagesConfig(after1, oneImage, [], [], initial);
    expect(after0).toEqual(initial);
  });

  it('normalizes invalid or duplicate restored slots cleanly', () => {
    const broken = baseConfig({ selected: [1, 1], sidePanes: 8, extraSelected: [1, 9, 2] });
    const normalized = normalizeSideSlots(broken, 4);
    expect(normalized.sidePanes).toBe(4);
    expect(activeSlotsFor(normalized, 4, true)).toEqual([1, 0, 2, 3]);
  });

  it('detects dimension mismatch across any active slot and recenters Fit on alignment change', () => {
    const images = [makeImage(0, 1920, 1080), makeImage(1, 1920, 1080), makeImage(2, 3840, 2160)];
    const mismatch = firstMismatchedActiveSlot(images, [0, 1, 2]);
    expect(mismatch?.slot).toBe(2);
    expect(mismatch?.other.id).toBe('img-2');

    const fitConfig = baseConfig({
      sidePanes: 3,
      extraSelected: [2],
      view: { zoom: null, center: { x: 1920, y: 1080 } },
    });
    const aligned = changeAlignmentMulti(fitConfig, images, 'original', 'width');
    expect(aligned.view.center).toEqual({ x: 960, y: 540 });
  });

  it('updates view cleanly when replacing an image in a multi-pane slot', () => {
    const oldImages = [
      makeImage(0, 1920, 1080),
      makeImage(1, 1920, 1080),
      makeImage(2, 1920, 1080),
    ];
    const nextImages = [makeImage(0, 3840, 2160), oldImages[1], oldImages[2]];
    const config = baseConfig({
      sidePanes: 3,
      extraSelected: [2],
      view: { zoom: 2, center: { x: 960, y: 540 } },
    });
    const updated = replaceOneImageConfig(config, oldImages, nextImages, 0, [], true);
    expect(updated.view.zoom).toBeCloseTo(1, 6);
    expect(updated.view.center).toEqual({ x: 1920, y: 1080 });
  });
});

describe('multi-pane atomic transitions and desktop viewport gating', () => {
  it('stages only newly changed or newly added slot URLs', () => {
    expect(
      pendingSlotUrls(['u0', 'u1'], ['u0', 'u1', 'u2', 'u3'], new Set(['u0', 'u1', 'u2', 'u3'])),
    ).toEqual([undefined, undefined, 'u2', 'u3']);

    expect(
      pendingSlotUrls(['u0', 'u1', 'u2'], ['u2', 'u1', 'u0'], new Set(['u0', 'u1', 'u2'])),
    ).toEqual(['u2', undefined, 'u0']);

    // If a committed URL was revoked, commit immediately without staging.
    expect(pendingSlotUrls(['revoked', 'u1'], ['u2', 'u1'], new Set(['u1', 'u2']))).toEqual([
      undefined,
      undefined,
    ]);
  });

  it('enables desktop multi-pane only on fine-pointer desktop layouts above the 620px mobile breakpoint', () => {
    expect(DESKTOP_MULTI_PANE_MIN_WIDTH).toBe(621);
    expect(desktopMultiPaneLayout(true, 1440)).toBe(true);
    expect(desktopMultiPaneLayout(true, 621)).toBe(true);
    expect(desktopMultiPaneLayout(true, 620)).toBe(false);
    expect(desktopMultiPaneLayout(false, 1440)).toBe(false);
  });

  it('falls back cleanly to 2-pane A/B when multiPaneAllowed flips off (portrait) and restores chosen panes when re-enabled (landscape)', () => {
    const config = baseConfig({ selected: [2, 0], sidePanes: 4, extraSelected: [3, 1] });
    expect(activeSlotsFor(config, 5, true)).toEqual([2, 0, 3, 1]);
    expect(activePaneCountFor(config, 5, false)).toBe(2);
    expect(activeSlotsFor(config, 5, false)).toEqual([2, 0]);
    expect(activeSlotsFor(config, 5, true)).toEqual([2, 0, 3, 1]);
    expect(normalizeSideSlots(config, 3)).toMatchObject({
      selected: [2, 0],
      sidePanes: 3,
      extraSelected: [1],
    });
  });
});
