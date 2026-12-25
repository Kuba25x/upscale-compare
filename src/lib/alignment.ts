import {
  MAX_SIDE_PANES,
  MAX_ZOOM,
  MIN_SIDE_PANES,
  MIN_ZOOM,
  type AlignmentChoices,
  type AlignmentMode,
  type Config,
  type LocalConfig,
  type LocalImage,
  type View,
} from '../../shared/model';
import { centerOf, clamp, comparisonGeometry, multiPaneGeometry, type Size } from './geometry';

export const alignmentOptions = [
  {
    mode: 'original',
    label: 'Original Size',
    description: 'Keep each image at its original relative pixel size.',
  },
  {
    mode: 'width',
    label: 'Match Width',
    description: 'Scale other images proportionally to match the width of A.',
  },
  {
    mode: 'height',
    label: 'Match Height',
    description: 'Scale other images proportionally to match the height of A.',
  },
] as const;

function nextUnusedImageIndex(imageCount: number, used: readonly number[]): number {
  for (let i = 0; i < imageCount; i++) {
    if (!used.includes(i)) return i;
  }
  return 0;
}

function isCenteredOn(view: View, bounds: Size): boolean {
  const center = centerOf(bounds);
  return Math.abs(center.x - view.center.x) <= 1e-6 && Math.abs(center.y - view.center.y) <= 1e-6;
}

/**
 * Validates and clamps `selected`, `sidePanes`, and `extraSelected` against `imageCount`
 * so restored or mutated configs always reference distinct loaded images across active slots.
 */
export function normalizeSideSlots(config: LocalConfig, imageCount: number): LocalConfig {
  const { sidePanes: rawPanes, extraSelected: rawExtra, ...base } = config;
  if (imageCount === 0) {
    return { ...base, selected: [0, 1] };
  }
  if (imageCount === 1) {
    return { ...base, selected: [0, 0] };
  }

  const maxPanes = Math.min(imageCount, MAX_SIDE_PANES);
  const sidePanes = clamp(Math.trunc(rawPanes ?? MIN_SIDE_PANES), MIN_SIDE_PANES, maxPanes);

  const used: number[] = [];
  const a = config.selected[0] >= 0 && config.selected[0] < imageCount ? config.selected[0] : 0;
  used.push(a);

  const b =
    config.selected[1] >= 0 && config.selected[1] < imageCount && !used.includes(config.selected[1])
      ? config.selected[1]
      : nextUnusedImageIndex(imageCount, used);
  used.push(b);

  const neededExtra = Math.max(0, sidePanes - MIN_SIDE_PANES);
  if (neededExtra === 0) {
    return { ...base, selected: [a, b] };
  }

  const extraSelected: number[] = [];
  const existingExtra = rawExtra ?? [];
  for (let i = 0; i < neededExtra; i++) {
    const candidate = existingExtra[i];
    const valid =
      candidate !== undefined &&
      candidate >= 0 &&
      candidate < imageCount &&
      !used.includes(candidate)
        ? candidate
        : nextUnusedImageIndex(imageCount, used);
    extraSelected.push(valid);
    used.push(valid);
  }

  return {
    ...base,
    selected: [a, b],
    sidePanes,
    extraSelected,
  };
}

export function activePaneCountFor(
  config: LocalConfig,
  imageCount: number,
  multiPaneAllowed: boolean,
): number {
  if (imageCount <= 0) return 0;
  if (imageCount === 1) return 1;
  if (multiPaneAllowed && config.mode === 'side') {
    return clamp(
      Math.trunc(config.sidePanes ?? MIN_SIDE_PANES),
      MIN_SIDE_PANES,
      Math.min(imageCount, MAX_SIDE_PANES),
    );
  }
  return MIN_SIDE_PANES;
}

export function activeSlotsFor(
  config: LocalConfig,
  imageCount: number,
  multiPaneAllowed: boolean,
): number[] {
  const count = activePaneCountFor(config, imageCount, multiPaneAllowed);
  if (count === 0) return [];
  if (count === 1) return [Math.min(Math.max(0, config.selected[0]), imageCount - 1)];

  const slots: number[] = [];
  const a = config.selected[0] >= 0 && config.selected[0] < imageCount ? config.selected[0] : 0;
  slots.push(a);

  const b =
    config.selected[1] >= 0 &&
    config.selected[1] < imageCount &&
    !slots.includes(config.selected[1])
      ? config.selected[1]
      : nextUnusedImageIndex(imageCount, slots);
  slots.push(b);

  const extra = config.extraSelected ?? [];
  for (let s = MIN_SIDE_PANES; s < count; s++) {
    const candidate = extra[s - MIN_SIDE_PANES];
    const valid =
      candidate !== undefined &&
      candidate >= 0 &&
      candidate < imageCount &&
      !slots.includes(candidate)
        ? candidate
        : nextUnusedImageIndex(imageCount, slots);
    slots.push(valid);
  }
  return slots;
}

export interface DetailsDisplayEntry {
  imageIndex: number;
  activeSlot: number | null;
}

/**
 * Orders loaded images for the `Comparison details` modal:
 * 1. Currently active comparison slots first, in exact active slot order (`A`–`J`).
 * 2. Any remaining loaded images below in `Manage Images` order without a slot badge.
 */
export function detailsDisplayOrder(
  imageCount: number,
  activeSlots: readonly number[],
): DetailsDisplayEntry[] {
  const seen = new Set<number>();
  const ordered: DetailsDisplayEntry[] = [];
  for (let slot = 0; slot < activeSlots.length; slot++) {
    const imageIndex = activeSlots[slot];
    if (imageIndex >= 0 && imageIndex < imageCount && !seen.has(imageIndex)) {
      seen.add(imageIndex);
      ordered.push({ imageIndex, activeSlot: slot });
    }
  }
  for (let imageIndex = 0; imageIndex < imageCount; imageIndex++) {
    if (!seen.has(imageIndex)) {
      ordered.push({ imageIndex, activeSlot: null });
    }
  }
  return ordered;
}

export function firstMismatchedActiveSlot(
  images: LocalImage[],
  activeSlots: readonly number[],
): { slot: number; a: LocalImage; other: LocalImage } | undefined {
  if (activeSlots.length < 2) return undefined;
  const a = images[activeSlots[0]];
  if (!a) return undefined;
  for (let slot = 1; slot < activeSlots.length; slot++) {
    const other = images[activeSlots[slot]];
    if (other && (other.width !== a.width || other.height !== a.height)) {
      return { slot, a, other };
    }
  }
  return undefined;
}

export function imagePair(
  images: LocalImage[],
  selected: Config['selected'],
): [string, string] | undefined {
  const [a, b] = selected.map((index) => images[index]?.id);
  if (a && b && a !== b) return a < b ? [a, b] : [b, a];
}

export function choiceFor(choices: AlignmentChoices, pair: [string, string] | undefined) {
  if (!pair) return undefined;
  return choices.find(({ pair: [a, b] }) => a === pair[0] && b === pair[1]) ?? choices.at(-1);
}

export function retainChoices(choices: AlignmentChoices, images: LocalImage[]): AlignmentChoices {
  if (images.length === 0 || choices.length === 0) return [];
  const ids = new Set(images.map(({ id }) => id));
  const retained = choices.filter(({ pair }) => pair.every((id) => ids.has(id)));
  return retained.length > 0 ? retained : [choices.at(-1)!];
}

export function preserveViewForAnchorChange(
  view: View,
  oldA: Size,
  newA: Size,
  mode: AlignmentMode,
  reversed: boolean,
): View {
  if (
    oldA.width <= 0 ||
    oldA.height <= 0 ||
    newA.width <= 0 ||
    newA.height <= 0 ||
    (Math.abs(oldA.width - newA.width) <= Number.EPSILON &&
      Math.abs(oldA.height - newA.height) <= Number.EPSILON)
  ) {
    return view;
  }

  // In Original Size, both images share the same source-pixel scale (relativeScale = 1),
  // so swapping A <-> B keeps both images at their exact same on-screen visual size and origin.
  if (reversed && mode === 'original') {
    return view;
  }

  const [zoomRatio, centerScaleX, centerScaleY] =
    mode === 'width'
      ? [oldA.width / newA.width, newA.width / oldA.width, newA.width / oldA.width]
      : mode === 'height'
        ? [oldA.height / newA.height, newA.height / oldA.height, newA.height / oldA.height]
        : [oldA.width / newA.width, newA.width / oldA.width, newA.height / oldA.height];

  return {
    zoom: view.zoom === null ? null : clamp(view.zoom * zoomRatio, MIN_ZOOM, MAX_ZOOM),
    center: {
      x: view.center.x * centerScaleX,
      y: view.center.y * centerScaleY,
    },
  };
}

export function selectImages<T extends LocalConfig | Config>(
  config: T,
  images: LocalImage[],
  selected: Config['selected'],
  choices: AlignmentChoices,
  centerFit: boolean,
  swap = true,
  oldA?: Size | null,
): T {
  const anchor = oldA === undefined ? images[config.selected[0]] : (oldA ?? undefined);
  const [a, b] = selected.map((index) => images[index]);
  if (!a) return { ...config, selected };
  if (!b || selected[0] === selected[1]) {
    const view =
      config.view.zoom === null
        ? centerFit
          ? { zoom: null, center: centerOf(a) }
          : config.view
        : anchor
          ? preserveViewForAnchorChange(config.view, anchor, a, 'original', false)
          : config.view;
    return {
      ...config,
      selected,
      view,
    };
  }
  const mode = choiceFor(choices, imagePair(images, selected))?.mode ?? 'original';
  const { bounds } = comparisonGeometry(a, b, mode);
  const reversed = swap && config.selected[0] === selected[1] && config.selected[1] === selected[0];
  let view: View;
  if (config.view.zoom !== null) {
    view = anchor
      ? preserveViewForAnchorChange(config.view, anchor, a, mode, reversed)
      : config.view;
  } else if (reversed) {
    view = anchor ? preserveViewForAnchorChange(config.view, anchor, a, mode, true) : config.view;
  } else if (centerFit || mode !== 'original') {
    view = { zoom: null, center: centerOf(bounds) };
  } else if (anchor) {
    view = preserveViewForAnchorChange(config.view, anchor, a, mode, false);
  } else {
    view = config.view;
  }
  return {
    ...config,
    selected,
    view,
  };
}

export function setSidePanesConfig(
  config: LocalConfig,
  images: LocalImage[],
  targetPanes: number,
  choices: AlignmentChoices,
): LocalConfig {
  if (images.length < 2) return config;
  const maxPanes = Math.min(images.length, MAX_SIDE_PANES);
  const target = clamp(Math.trunc(targetPanes), MIN_SIDE_PANES, maxPanes);
  const currentPanes = clamp(
    Math.trunc(config.sidePanes ?? MIN_SIDE_PANES),
    MIN_SIDE_PANES,
    maxPanes,
  );
  const neededExtra = Math.max(0, target - MIN_SIDE_PANES);
  if (currentPanes === target && (config.extraSelected?.length ?? 0) === neededExtra) {
    return config;
  }

  const mode = choiceFor(choices, imagePair(images, config.selected))?.mode ?? 'original';
  const oldSlots = activeSlotsFor(config, images.length, true);
  const oldBounds = multiPaneGeometry(oldSlots.map((i) => images[i]).filter(Boolean), mode).bounds;
  const wasCentered = config.view.zoom === null && isCenteredOn(config.view, oldBounds);

  const normalized = normalizeSideSlots({ ...config, sidePanes: target }, images.length);
  if (wasCentered) {
    const newSlots = activeSlotsFor(normalized, images.length, true);
    const newBounds = multiPaneGeometry(
      newSlots.map((i) => images[i]).filter(Boolean),
      mode,
    ).bounds;
    return {
      ...normalized,
      view: { zoom: null, center: centerOf(newBounds) },
    };
  }
  return normalized;
}

export function selectMultiPaneSlot(
  config: LocalConfig,
  images: LocalImage[],
  slot: number,
  targetIndex: number,
  choices: AlignmentChoices,
  multiPaneAllowed: boolean,
  centerFit = true,
): LocalConfig {
  if (images.length < 2 || targetIndex < 0 || targetIndex >= images.length) return config;
  const count = activePaneCountFor(config, images.length, multiPaneAllowed);
  if (count < 3) {
    if (slot !== 0 && slot !== 1) return config;
    if (config.selected[slot] === targetIndex) return config;
    const selected: [number, number] = [...config.selected];
    if (selected[1 - slot] === targetIndex) selected[1 - slot] = selected[slot];
    selected[slot] = targetIndex;
    return selectImages(config, images, selected, choices, centerFit);
  }

  const slots = activeSlotsFor(config, images.length, true);
  if (slot < 0 || slot >= slots.length || slots[slot] === targetIndex) return config;

  const oldIndex = slots[slot];
  const oldAIndex = slots[0];
  const oldA = images[oldAIndex];
  const mode = choiceFor(choices, imagePair(images, config.selected))?.mode ?? 'original';
  const oldBounds = multiPaneGeometry(slots.map((i) => images[i]).filter(Boolean), mode).bounds;
  const wasCentered = config.view.zoom === null && isCenteredOn(config.view, oldBounds);

  const swappedWith = slots.indexOf(targetIndex);
  if (swappedWith !== -1) {
    slots[swappedWith] = oldIndex;
  }
  slots[slot] = targetIndex;

  const nextSelected: [number, number] = [slots[0], slots[1]];
  const nextExtra = slots.slice(MIN_SIDE_PANES);
  const nextMode = choiceFor(choices, imagePair(images, nextSelected))?.mode ?? mode;
  const newBounds = multiPaneGeometry(slots.map((i) => images[i]).filter(Boolean), nextMode).bounds;

  const aChanged = slots[0] !== oldAIndex;
  const reversed = swappedWith !== -1;
  let view = config.view;

  if (aChanged && oldA) {
    const newA = images[slots[0]];
    if (config.view.zoom !== null) {
      view = preserveViewForAnchorChange(config.view, oldA, newA, nextMode, reversed);
    } else if (wasCentered) {
      view = { zoom: null, center: centerOf(newBounds) };
    } else {
      view = preserveViewForAnchorChange(config.view, oldA, newA, nextMode, reversed);
    }
  } else if (wasCentered) {
    view = { zoom: null, center: centerOf(newBounds) };
  }

  return {
    ...config,
    selected: nextSelected,
    sidePanes: slots.length,
    extraSelected: nextExtra,
    view,
  };
}

export function removeImagesConfig(
  config: LocalConfig,
  oldImages: LocalImage[],
  nextImages: LocalImage[],
  nextChoices: AlignmentChoices,
  initialConfig: LocalConfig,
): LocalConfig {
  const oldA = oldImages[config.selected[0]] ?? null;
  if (nextImages.length === 0) return initialConfig;
  if (nextImages.length === 1) {
    const { sidePanes: _s, extraSelected: _e, ...base } = config;
    return selectImages(base, nextImages, [0, 0], nextChoices, true, false, oldA);
  }

  const desiredPanes = clamp(
    Math.trunc(config.sidePanes ?? MIN_SIDE_PANES),
    MIN_SIDE_PANES,
    Math.min(nextImages.length, MAX_SIDE_PANES),
  );
  if (desiredPanes <= MIN_SIDE_PANES) {
    const { sidePanes: _s, extraSelected: _e, ...base } = config;
    const [a, b] = config.selected.map((i) => nextImages.indexOf(oldImages[i]));
    return selectImages(
      base,
      nextImages,
      [a < 0 ? (b === 0 ? 1 : 0) : a, b < 0 ? (a === 0 ? 1 : 0) : b],
      nextChoices,
      true,
      false,
      oldA,
    );
  }

  const oldSlots = [config.selected[0], config.selected[1], ...(config.extraSelected ?? [])];
  const used: number[] = [];
  const resolved: Array<number | undefined> = [];
  for (let s = 0; s < desiredPanes; s++) {
    const oldImage = oldSlots[s] !== undefined ? oldImages[oldSlots[s]] : undefined;
    const found = oldImage ? nextImages.indexOf(oldImage) : -1;
    if (found >= 0 && !used.includes(found)) {
      used.push(found);
      resolved.push(found);
    } else {
      resolved.push(undefined);
    }
  }
  const finalSlots = resolved.map((slot) => {
    if (slot !== undefined) return slot;
    const fill = nextUnusedImageIndex(nextImages.length, used);
    used.push(fill);
    return fill;
  });

  const nextSelected: [number, number] = [finalSlots[0], finalSlots[1]];
  const mode = choiceFor(nextChoices, imagePair(nextImages, nextSelected))?.mode ?? 'original';
  const newBounds = multiPaneGeometry(
    finalSlots.map((i) => nextImages[i]).filter(Boolean),
    mode,
  ).bounds;
  const newA = nextImages[finalSlots[0]];
  const view: View =
    config.view.zoom !== null
      ? oldA && newA
        ? preserveViewForAnchorChange(config.view, oldA, newA, mode, false)
        : config.view
      : { zoom: null, center: centerOf(newBounds) };

  return {
    ...config,
    selected: nextSelected,
    sidePanes: desiredPanes,
    extraSelected: finalSlots.slice(MIN_SIDE_PANES),
    view,
  };
}

export function replaceOneImageConfig(
  config: LocalConfig,
  oldImages: LocalImage[],
  nextImages: LocalImage[],
  replacedIndex: number,
  nextChoices: AlignmentChoices,
  multiPaneAllowed: boolean,
): LocalConfig {
  const oldA = oldImages[config.selected[0]] ?? oldImages[0] ?? null;
  const count = activePaneCountFor(config, oldImages.length, multiPaneAllowed);
  if (count < 3) {
    return config.selected.includes(replacedIndex)
      ? selectImages(config, nextImages, config.selected, nextChoices, true, true, oldA)
      : config;
  }

  const slots = activeSlotsFor(config, nextImages.length, true);
  if (!slots.includes(replacedIndex)) return config;

  const mode = choiceFor(nextChoices, imagePair(nextImages, config.selected))?.mode ?? 'original';
  const oldBounds = multiPaneGeometry(slots.map((i) => oldImages[i]).filter(Boolean), mode).bounds;
  const wasCentered = config.view.zoom === null && isCenteredOn(config.view, oldBounds);
  const aReplaced = replacedIndex === slots[0];
  let view = config.view;

  if (config.view.zoom !== null) {
    if (aReplaced && oldA && nextImages[slots[0]]) {
      view = preserveViewForAnchorChange(config.view, oldA, nextImages[slots[0]], mode, false);
    }
  } else if (aReplaced || wasCentered) {
    const newBounds = multiPaneGeometry(
      slots.map((i) => nextImages[i]).filter(Boolean),
      mode,
    ).bounds;
    view = { zoom: null, center: centerOf(newBounds) };
  }

  return { ...config, view };
}

export function changeAlignment<T extends LocalConfig | Config>(
  config: T,
  a: LocalImage,
  b: LocalImage,
  from: AlignmentMode,
  to: AlignmentMode,
): T {
  if (from === to || config.view.zoom !== null) return config;
  const center = centerOf(comparisonGeometry(a, b, from).bounds);
  if (
    Math.abs(center.x - config.view.center.x) > 1e-6 ||
    Math.abs(center.y - config.view.center.y) > 1e-6
  )
    return config;
  return { ...config, view: { zoom: null, center: centerOf(comparisonGeometry(a, b, to).bounds) } };
}

export function changeAlignmentMulti<T extends LocalConfig | Config>(
  config: T,
  activeImages: LocalImage[],
  from: AlignmentMode,
  to: AlignmentMode,
): T {
  if (from === to || config.view.zoom !== null || activeImages.length < 2) return config;
  const oldBounds = multiPaneGeometry(activeImages, from).bounds;
  if (!isCenteredOn(config.view, oldBounds)) return config;
  const newBounds = multiPaneGeometry(activeImages, to).bounds;
  return { ...config, view: { zoom: null, center: centerOf(newBounds) } };
}
