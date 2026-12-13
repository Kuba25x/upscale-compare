import {
  MAX_SIDE_PANES,
  MAX_ZOOM,
  MIN_SIDE_PANES,
  MIN_ZOOM,
  type AlignmentMode,
  type View,
} from '../../shared/model';

export interface Size {
  width: number;
  height: number;
}
export interface Point {
  x: number;
  y: number;
}
export function alignedSizeFor(a: Size, other: Size, mode: AlignmentMode) {
  const relativeScale =
    mode === 'width'
      ? other.width > 0
        ? a.width / other.width
        : 1
      : mode === 'height'
        ? other.height > 0
          ? a.height / other.height
          : 1
        : 1;
  const aligned: Size = {
    width: mode === 'width' ? a.width : other.width * relativeScale,
    height: mode === 'height' ? a.height : other.height * relativeScale,
  };
  return { relativeScale, aligned };
}
export function comparisonGeometry(a: Size, b: Size, mode: AlignmentMode) {
  const { relativeScale, aligned: alignedB } = alignedSizeFor(a, b, mode);
  return {
    relativeScale,
    alignedB,
    bounds: {
      width: Math.max(a.width, alignedB.width),
      height: Math.max(a.height, alignedB.height),
    },
  };
}
export interface MultiPaneGeometry {
  relativeScales: number[];
  alignedSizes: Size[];
  bounds: Size;
}
export function multiPaneGeometry(sizes: Size[], mode: AlignmentMode): MultiPaneGeometry {
  if (sizes.length === 0) {
    return { relativeScales: [], alignedSizes: [], bounds: { width: 1, height: 1 } };
  }
  const a = sizes[0];
  const relativeScales: number[] = [1];
  const alignedSizes: Size[] = [a];
  let width = a.width;
  let height = a.height;
  for (let i = 1; i < sizes.length; i++) {
    const { relativeScale, aligned } = alignedSizeFor(a, sizes[i], mode);
    relativeScales.push(relativeScale);
    alignedSizes.push(aligned);
    width = Math.max(width, aligned.width);
    height = Math.max(height, aligned.height);
  }
  return { relativeScales, alignedSizes, bounds: { width, height } };
}
export function panelSizeForPanes(stage: Size, sideMode: boolean, paneCount: number): Size {
  if (!sideMode) {
    return { width: stage.width, height: stage.height };
  }
  const count = clamp(Math.trunc(paneCount), MIN_SIDE_PANES, MAX_SIDE_PANES);
  const seams = count - 1;
  return {
    width: (stage.width - seams) / count,
    height: stage.height,
  };
}
export function sidePaneOffsetX(paneIndex: number, panelWidth: number): number {
  return paneIndex * (panelWidth + 1);
}
export function sidePaneIndexAtX(localX: number, panelWidth: number, paneCount: number): number {
  const count = clamp(Math.trunc(paneCount), MIN_SIDE_PANES, MAX_SIDE_PANES);
  const stride = Math.max(1, panelWidth) + 1;
  const raw = Math.floor(localX / stride);
  if (!Number.isFinite(raw) || raw <= 0) return 0;
  return Math.min(count - 1, raw);
}
export const centerOf = (bounds: Size): Point => ({ x: bounds.width / 2, y: bounds.height / 2 });
export const clamp = (value: number, min: number, max: number) =>
  Math.min(max, Math.max(min, value));
export function scaleFor(view: View, panel: Size, image: Size, dpr: number): number {
  return view.zoom === null
    ? Math.min(panel.width / image.width, panel.height / image.height)
    : view.zoom / dpr;
}
export function originFor(
  view: View,
  panel: Size,
  scale: number,
  dpr: number,
  panelPosition: Point = { x: 0, y: 0 },
): Point {
  const origin = {
    x: panel.width / 2 - view.center.x * scale,
    y: panel.height / 2 - view.center.y * scale,
  };
  // Snap to physical pixels at integer source-pixel zoom levels.
  if (view.zoom !== null && Number.isInteger(view.zoom)) {
    return {
      x: Math.round((origin.x + panelPosition.x) * dpr) / dpr - panelPosition.x,
      y: Math.round((origin.y + panelPosition.y) * dpr) / dpr - panelPosition.y,
    };
  }
  return origin;
}
export function zoomAt(
  view: View,
  oldScale: number,
  nextZoom: number,
  offset: Point,
  dpr: number,
  panel?: Size,
  panelPosition?: Point,
): View {
  const zoom = clamp(nextZoom, MIN_ZOOM, MAX_ZOOM);
  const nextScale = zoom / dpr;
  const origin = panel ? originFor(view, panel, oldScale, dpr, panelPosition) : null;
  const center =
    panel && origin
      ? { x: (panel.width / 2 - origin.x) / oldScale, y: (panel.height / 2 - origin.y) / oldScale }
      : view.center;
  return {
    zoom,
    center: {
      x: center.x + offset.x / oldScale - offset.x / nextScale,
      y: center.y + offset.y / oldScale - offset.y / nextScale,
    },
  };
}
export function panBy(view: View, delta: Point, scale: number): View {
  return {
    ...view,
    center: { x: view.center.x - delta.x / scale, y: view.center.y - delta.y / scale },
  };
}

export function pinchAt(
  view: View,
  oldScale: number,
  nextZoom: number,
  oldOffset: Point,
  nextOffset: Point,
  dpr: number,
  panel: Size,
  panelPosition: Point,
): View {
  const zoom = clamp(nextZoom, MIN_ZOOM, MAX_ZOOM);
  const nextScale = zoom / dpr;
  const origin = originFor(view, panel, oldScale, dpr, panelPosition);
  // Use the rendered source point once; snapping an intermediate pan introduces drift.
  return {
    zoom,
    center: {
      x: (panel.width / 2 + oldOffset.x - origin.x) / oldScale - nextOffset.x / nextScale,
      y: (panel.height / 2 + oldOffset.y - origin.y) / oldScale - nextOffset.y / nextScale,
    },
  };
}
