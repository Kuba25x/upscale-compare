import {
  MAX_ZOOM,
  MIN_ZOOM,
  type AlignmentChoices,
  type AlignmentMode,
  type Config,
  type LocalImage,
  type View,
} from '../../shared/model';
import { centerOf, clamp, comparisonGeometry, type Size } from './geometry';

export const alignmentOptions = [
  {
    mode: 'original',
    label: 'Original Size',
    description: 'Keep each image at its original relative pixel size.',
  },
  {
    mode: 'width',
    label: 'Match Width',
    description: 'Scale image B proportionally to match the width of A.',
  },
  {
    mode: 'height',
    label: 'Match Height',
    description: 'Scale image B proportionally to match the height of A.',
  },
] as const;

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

export function selectImages(
  config: Config,
  images: LocalImage[],
  selected: Config['selected'],
  choices: AlignmentChoices,
  centerFit: boolean,
  swap = true,
  oldA?: Size | null,
): Config {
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

export function changeAlignment(
  config: Config,
  a: LocalImage,
  b: LocalImage,
  from: AlignmentMode,
  to: AlignmentMode,
): Config {
  if (from === to || config.view.zoom !== null) return config;
  const center = centerOf(comparisonGeometry(a, b, from).bounds);
  if (
    Math.abs(center.x - config.view.center.x) > 1e-6 ||
    Math.abs(center.y - config.view.center.y) > 1e-6
  )
    return config;
  return { ...config, view: { zoom: null, center: centerOf(comparisonGeometry(a, b, to).bounds) } };
}
