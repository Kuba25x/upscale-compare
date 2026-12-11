import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ComponentPropsWithRef,
  type ReactElement,
  type ReactNode,
  type TouchEvent as ReactTouchEvent,
} from 'react';
import { snapshotContacts, sameContacts, samePositions } from '../lib/contact-snapshot';
import type { Point } from '../lib/geometry';
import {
  ChevronLeft,
  ChevronRight,
  Expand,
  Info,
  Keyboard,
  Minus,
  Plus,
  Shrink,
} from 'lucide-react';
import {
  MAX_ZOOM,
  MIN_ZOOM,
  type AlignmentMode,
  type Config,
  type LocalImage,
  type View,
} from '../../shared/model';
import {
  gestureDiagnostics,
  observeGestureEvents,
  diagnosticViewport,
  type DiagnosticData,
} from '../lib/gesture-diagnostics';
import { WEB_PRESENTATION, type ComparisonPresentation } from '../lib/comparison-presentation';
import {
  clamp,
  comparisonGeometry,
  originFor,
  panBy,
  pinchAt,
  scaleFor,
  zoomAt,
} from '../lib/geometry';
import {
  pendingImageUrls,
  waitForDecodedImage,
  type CommittedImageUrls,
} from '../lib/image-transition';
import { PhoneZoomMenu } from './PhoneZoomMenu';
import { ViewportImage } from './ViewportImage';
import type { PopoverChange } from './useAnchoredPopover';

/** The platform may decorate this control without changing viewer geometry. */
export type FullscreenControl = (
  button: ReactElement<ComponentPropsWithRef<'button'>>,
) => ReactNode;

const formatPhysicalZoom = (zoom: number) =>
  `${(zoom * 100).toLocaleString('en', { maximumSignificantDigits: 4 })}%`;

interface Props {
  images: LocalImage[];
  config: Config;
  alignment: AlignmentMode;
  onChange: (update: (previous: Config) => Config) => void;
  onSwap: () => void;
  onCycleImage: (direction: 'previous' | 'next') => void;
  onMetadata: () => void;
  onHelp: () => void;
  onPhonePopoverChange?: PopoverChange;
  onImageError?: () => void;
  fullscreenOverride?: boolean;
  onToggleFullscreen?: () => void | Promise<void>;
  renderFullscreenControl?: FullscreenControl;
  minimalistExitLabel?: string;
  presentation?: ComparisonPresentation;
}
export function Viewer({
  images,
  config,
  alignment,
  onChange,
  onSwap,
  onCycleImage,
  onMetadata,
  onHelp,
  onPhonePopoverChange,
  onImageError,
  fullscreenOverride,
  onToggleFullscreen,
  renderFullscreenControl,
  minimalistExitLabel = 'Exit fullscreen',
  presentation = WEB_PRESENTATION,
}: Props) {
  const comparisonFullscreen = presentation.minimalist;
  const compactZoom = presentation.compact || Boolean(presentation.phone);
  const fullscreenAtEnd = presentation.edgeToEdge || compactZoom;
  const wasComparisonFullscreen = useRef(false);
  const stage = useRef<HTMLDivElement>(null);
  const fullscreenTrigger = useRef<HTMLButtonElement>(null);
  const dividerDrag = useRef<{ pointer: number; grab: number; split: number } | null>(null);
  const [size, setSize] = useState({ width: 1, height: 1, x: 0, y: 0 });
  const [dpr, setDpr] = useState(window.devicePixelRatio || 1);
  const [fullscreen, setFullscreen] = useState(false);
  const pointers = useRef(new Map<number, { x: number; y: number; pointerType: string }>());
  const touchContacts = useRef(new Map<number, Point>());
  const nativeTouchSeen = useRef(false);
  const pinchRightPanel = useRef<boolean | null>(null);
  const touchPinch = useRef(false);
  const [panning, setPanning] = useState(false);
  const endPointer = useCallback((pointerId: number, reason = 'pointerup') => {
    pointers.current.delete(pointerId);
    if (pointers.current.size < 2 && touchContacts.current.size < 2) pinchRightPanel.current = null;
    const element = stage.current;
    if (element?.hasPointerCapture(pointerId)) element.releasePointerCapture(pointerId);
    if (gestureDiagnostics?.recording)
      gestureDiagnostics.record('pointer-end', {
        pointerId,
        reason,
        remainingIds: [...pointers.current.keys()],
      });
    setPanning(
      touchContacts.current.size > 0 ||
        [...pointers.current.values()].some(
          (point) => !nativeTouchSeen.current || point.pointerType !== 'touch',
        ),
    );
  }, []);
  const cancelPanning = useCallback(() => {
    const element = stage.current;
    const divider = element?.querySelector<HTMLElement>('[role="slider"]');
    if (dividerDrag.current && divider?.hasPointerCapture(dividerDrag.current.pointer))
      divider.releasePointerCapture(dividerDrag.current.pointer);
    dividerDrag.current = null;
    for (const pointerId of pointers.current.keys()) {
      if (element?.hasPointerCapture(pointerId)) element.releasePointerCapture(pointerId);
    }
    pointers.current.clear();
    touchContacts.current.clear();
    pinchRightPanel.current = null;
    if (gestureDiagnostics?.recording) gestureDiagnostics.record('cancel-all', {});
    setPanning(false);
  }, []);
  useEffect(() => {
    const visibilityChange = () => {
      if (document.hidden) cancelPanning();
    };
    window.addEventListener('blur', cancelPanning);
    document.addEventListener('visibilitychange', visibilityChange);
    const element = stage.current;
    return () => {
      window.removeEventListener('blur', cancelPanning);
      document.removeEventListener('visibilitychange', visibilityChange);
      for (const pointerId of pointers.current.keys()) {
        if (element?.hasPointerCapture(pointerId)) element.releasePointerCapture(pointerId);
      }
      pointers.current.clear();
      touchContacts.current.clear();
    };
  }, [cancelPanning]);
  const singleImage = images.length < 2;
  const a = images[config.selected[0]] ?? images[0];
  const b = singleImage ? undefined : images[config.selected[1]];
  const effectiveSide = !singleImage && config.mode === 'side';
  const { bounds, alignedB, relativeScale } = b
    ? comparisonGeometry(a, b, alignment)
    : {
        bounds: { width: a.width, height: a.height },
        alignedB: { width: a.width, height: a.height },
        relativeScale: 1,
      };
  const panel = {
    width: effectiveSide ? (size.width - 1) / 2 : size.width,
    height: size.height,
  };
  const scale = scaleFor(config.view, panel, bounds, dpr);

  const targetSnapshot = { a, b, config, alignment, singleImage };
  const [committedUrls, setCommittedUrls] = useState<CommittedImageUrls>(() => ({
    a: a.url,
    b: b?.url,
  }));
  const committedSnapshot = useRef(targetSnapshot);
  const stagingA = useRef<HTMLImageElement | null>(null);
  const stagingB = useRef<HTMLImageElement | null>(null);
  const decodedImages = useRef(new Map<string, HTMLImageElement>());
  const onImageErrorRef = useRef(onImageError);
  onImageErrorRef.current = onImageError;

  const availableUrls = new Set(images.map((image) => image.url));
  const pendingUrls = pendingImageUrls(committedUrls, { a: a.url, b: b?.url }, availableUrls);
  const pendingA = pendingUrls.a ? a : undefined;
  const pendingB = pendingUrls.b ? b : undefined;
  const isTransitioning = Boolean(pendingA || pendingB);

  const displayed = isTransitioning ? committedSnapshot.current : targetSnapshot;
  const displayA = displayed.a;
  const displayB = displayed.b;
  const displayConfig = displayed.config;
  const displayAlignment = displayed.alignment;
  const displaySingleImage = displayed.singleImage;
  const displayEffectiveSide = !displaySingleImage && displayConfig.mode === 'side';
  const {
    bounds: displayBounds,
    alignedB: displayAlignedB,
    relativeScale: displayRelativeScale,
  } = displayB
    ? comparisonGeometry(displayA, displayB, displayAlignment)
    : {
        bounds: { width: displayA.width, height: displayA.height },
        alignedB: { width: displayA.width, height: displayA.height },
        relativeScale: 1,
      };
  const displayPanel = {
    width: displayEffectiveSide ? (size.width - 1) / 2 : size.width,
    height: size.height,
  };
  const displayScale = scaleFor(displayConfig.view, displayPanel, displayBounds, dpr);
  const scaledZoom = (zoom: number) =>
    `Image A: ${formatPhysicalZoom(zoom)}. Image B: ${formatPhysicalZoom(zoom * displayRelativeScale)}.`;
  const zoomDescription = displayRelativeScale === 1 ? undefined : scaledZoom(displayScale * dpr);

  useLayoutEffect(() => {
    if (isTransitioning) return;
    committedSnapshot.current = targetSnapshot;
    if (committedUrls.a !== a.url || committedUrls.b !== b?.url) {
      setCommittedUrls({ a: a.url, b: b?.url });
    }
  });

  useEffect(() => {
    if (!isTransitioning) return;
    let cancelled = false;
    const entries: Array<{ url: string; element: HTMLImageElement }> = [];
    if (pendingA && stagingA.current)
      entries.push({ url: pendingA.url, element: stagingA.current });
    if (pendingB && stagingB.current)
      entries.push({ url: pendingB.url, element: stagingB.current });
    if (entries.length === 0) {
      setCommittedUrls({ a: a.url, b: b?.url });
      return;
    }
    void Promise.all(entries.map(({ element }) => waitForDecodedImage(element))).then((results) => {
      if (cancelled) return;
      for (let i = 0; i < entries.length; i++) {
        if (results[i]) decodedImages.current.set(entries[i].url, entries[i].element);
      }
      const activeUrls = new Set([a.url, b?.url].filter(Boolean));
      for (const url of decodedImages.current.keys()) {
        if (!activeUrls.has(url)) decodedImages.current.delete(url);
      }
      const failed = results.some((ok) => !ok);
      setCommittedUrls({ a: a.url, b: b?.url });
      if (failed) onImageErrorRef.current?.();
    });
    return () => {
      cancelled = true;
    };
  }, [isTransitioning, pendingA?.url, pendingB?.url, a.url, b?.url, displayEffectiveSide]);

  const latest = useRef({ config, panel, bounds, dpr, singleImage, effectiveSide });
  latest.current = { config, panel, bounds, dpr, singleImage, effectiveSide };
  const diagnosticFrame = useRef<DiagnosticData>({});
  const diagnosticCommit = useRef(0);
  const diagnosticPointers = useCallback(() => {
    const element = stage.current;
    const divider = element?.querySelector('[role="slider"]');
    const activePointers = [...pointers.current].slice(0, 16).map(([id, point]) => ({
      id,
      x: point.x,
      y: point.y,
      stageCapture: element?.hasPointerCapture(id) ?? false,
      dividerCapture: divider?.hasPointerCapture(id) ?? false,
    }));
    return {
      activePointers,
      touchContacts: [...touchContacts.current].map(([id, point]) => ({ id, ...point })),
      nativeTouchSeen: nativeTouchSeen.current,
      touchDistance:
        touchContacts.current.size < 2
          ? null
          : (() => {
              const [first, second] = [...touchContacts.current.values()];
              return Math.hypot(second.x - first.x, second.y - first.y);
            })(),
      cachedDistance:
        activePointers.length < 2
          ? null
          : Math.hypot(
              activePointers[1].x - activePointers[0].x,
              activePointers[1].y - activePointers[0].y,
            ),
      lockedRightPanel: pinchRightPanel.current,
      touchPinch: touchPinch.current,
    };
  }, []);
  useEffect(() => {
    if (!gestureDiagnostics) return;
    const element = stage.current!;
    const removeProvider = gestureDiagnostics.setProvider(() => ({
      frame: diagnosticFrame.current,
      ...diagnosticPointers(),
      viewport: diagnosticViewport(),
      touchAction: getComputedStyle(element).touchAction,
    }));
    const removeEvents = observeGestureEvents(element, gestureDiagnostics, diagnosticPointers);
    return () => {
      removeEvents();
      removeProvider();
    };
  }, [diagnosticPointers]);
  useEffect(() => {
    if (!gestureDiagnostics) return;
    const frame = {
      commitIndex: ++diagnosticCommit.current,
      mode: displayConfig.mode,
      divider: displayConfig.divider,
      view: { zoom: displayConfig.view.zoom, center: { ...displayConfig.view.center } },
      scale: displayScale,
      dpr,
      stage: { ...size },
      panel: { ...displayPanel },
      bounds: { ...displayBounds },
      imageDimensions: (displayB ? [displayA, displayB] : [displayA]).map((image) => ({
        width: image.width,
        height: image.height,
      })),
      renderedStyles: [
        ...stage.current!.querySelectorAll<HTMLImageElement>('.comparison-image'),
      ].map((image, index) => ({
        side: index === 0 ? 'A' : 'B',
        width: image.style.width,
        height: image.style.height,
        transform: image.style.transform,
        imageRendering: image.style.imageRendering,
      })),
    };
    diagnosticFrame.current = frame;
    if (gestureDiagnostics.recording) gestureDiagnostics.record('commit', frame);
  }, [displayConfig, size, dpr, images, committedUrls]);

  const measurement = useRef<{
    width: number;
    height: number;
    x: number;
    y: number;
    dpr: number;
  } | null>(null);
  const measureStage = useCallback(
    (cancelOnChange = false) => {
      if (!stage.current) return;
      const rect = stage.current.getBoundingClientRect();
      const next = {
        width: rect.width,
        height: rect.height,
        x: rect.left,
        y: rect.top,
        dpr: window.devicePixelRatio || 1,
      };
      const previous = measurement.current;
      if (
        previous &&
        Object.keys(next).every(
          (key) => next[key as keyof typeof next] === previous[key as keyof typeof next],
        )
      )
        return;
      if (cancelOnChange) cancelPanning();
      measurement.current = next;
      setSize({ width: next.width, height: next.height, x: next.x, y: next.y });
      setDpr(next.dpr);
    },
    [cancelPanning],
  );

  // Resize the existing image layers before painting a managed layout transition.
  useLayoutEffect(() => {
    if ((!presentation.edgeToEdge && presentation.viewportKey === undefined) || !stage.current)
      return;
    cancelPanning();
    measureStage();
    if (comparisonFullscreen) stage.current.focus({ preventScroll: true });
    else if (wasComparisonFullscreen.current)
      fullscreenTrigger.current?.focus({ preventScroll: true });
    wasComparisonFullscreen.current = comparisonFullscreen;
  }, [
    comparisonFullscreen,
    presentation.edgeToEdge,
    presentation.viewportKey,
    cancelPanning,
    measureStage,
  ]);

  useEffect(() => {
    const resize = () => measureStage(true);
    const observer = new ResizeObserver(resize);
    observer.observe(stage.current!);
    window.addEventListener('resize', resize);
    const viewport = window.visualViewport;
    viewport?.addEventListener('resize', resize);
    viewport?.addEventListener('scroll', resize);
    const fullscreenChange = () => setFullscreen(Boolean(document.fullscreenElement));
    document.addEventListener('fullscreenchange', fullscreenChange);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', resize);
      viewport?.removeEventListener('resize', resize);
      viewport?.removeEventListener('scroll', resize);
      document.removeEventListener('fullscreenchange', fullscreenChange);
    };
  }, [measureStage]);
  const updateView = (action: (view: View) => View) =>
    onChange((previous) => ({ ...previous, view: action(previous.view) }));
  const setZoom = (zoom: number | null) =>
    updateView((view) => ({
      ...view,
      zoom,
      ...(zoom === null ? { center: { x: bounds.width / 2, y: bounds.height / 2 } } : {}),
    }));
  const toggleFullscreen = async () => {
    try {
      if (onToggleFullscreen) {
        await onToggleFullscreen();
        return;
      }
      if (document.fullscreenElement) await document.exitFullscreen();
      else await document.documentElement.requestFullscreen();
    } catch {
      onHelp();
    }
  };
  useEffect(() => {
    const element = stage.current!;
    const wheel = (event: WheelEvent) => {
      if (event.target instanceof Element && event.target.closest('.zoom-presets')) return;
      event.preventDefault();
      const diagnosticEvent = gestureDiagnostics?.eventId(event);
      if (gestureDiagnostics?.recording)
        gestureDiagnostics.record('wheel-handler', {
          eventId: diagnosticEvent,
          ignored:
            touchPinch.current && (pointers.current.size > 0 || touchContacts.current.size > 0),
        });
      // A touch pinch owns zoom until its contacts end; do not apply a second stream.
      if (touchPinch.current && (pointers.current.size > 0 || touchContacts.current.size > 0))
        return;
      const {
        panel: currentPanel,
        bounds: currentBounds,
        dpr: ratio,
        effectiveSide: currentSide,
      } = latest.current;
      const rect = stage.current!.getBoundingClientRect();
      let x = event.clientX - rect.left;
      const rightPanel = currentSide && x > currentPanel.width;
      if (rightPanel) x -= currentPanel.width + 1;
      const offset = {
        x: x - currentPanel.width / 2,
        y: event.clientY - rect.top - currentPanel.height / 2,
      };
      onChange((previous) => {
        const oldScale = scaleFor(previous.view, currentPanel, currentBounds, ratio);
        const nextView = zoomAt(
          previous.view,
          oldScale,
          oldScale * ratio * Math.exp(-event.deltaY * 0.0015),
          offset,
          ratio,
          currentPanel,
          { x: rect.left + (rightPanel ? currentPanel.width + 1 : 0), y: rect.top },
        );
        if (gestureDiagnostics?.recording)
          gestureDiagnostics.record('calculation', {
            eventId: diagnosticEvent,
            source: 'wheel',
            before: previous.view,
            after: nextView,
            oldScale,
            requestedZoom: oldScale * ratio * Math.exp(-event.deltaY * 0.0015),
            deltaY: event.deltaY,
            offset,
            dpr: ratio,
            panel: currentPanel,
          });
        return { ...previous, view: nextView };
      });
    };
    element.addEventListener('wheel', wheel, { passive: false });
    return () => element.removeEventListener('wheel', wheel);
  }, [onChange]);
  useEffect(() => {
    const keyboard = (event: KeyboardEvent) => {
      if (
        document.querySelector('dialog[open]') ||
        (event.target as HTMLElement).closest('input,select,textarea,button,[contenteditable]') ||
        event.ctrlKey ||
        event.metaKey ||
        event.altKey
      )
        return;
      const {
        panel: currentPanel,
        bounds: currentBounds,
        dpr: ratio,
        singleImage: isSingle,
      } = latest.current;
      const fit = () =>
        onChange((previous) => ({
          ...previous,
          view: { zoom: null, center: { x: currentBounds.width / 2, y: currentBounds.height / 2 } },
        }));
      const comparisonKeys = ['s', 'v', 'x', '[', ']'];
      if (
        [
          '0',
          '1',
          '2',
          '4',
          '+',
          '=',
          '-',
          'f',
          '?',
          'ArrowLeft',
          'ArrowRight',
          'ArrowUp',
          'ArrowDown',
          ...(isSingle ? [] : comparisonKeys),
        ].includes(event.key)
      )
        event.preventDefault();
      if (event.key === '0') fit();
      if (['1', '2', '4'].includes(event.key))
        onChange((previous) => ({
          ...previous,
          view: { ...previous.view, zoom: Number(event.key) },
        }));
      if (['+', '=', '-'].includes(event.key))
        onChange((previous) => ({
          ...previous,
          view: {
            ...previous.view,
            zoom: clamp(
              scaleFor(previous.view, currentPanel, currentBounds, ratio) *
                ratio *
                (event.key === '-' ? 1 / 1.25 : 1.25),
              MIN_ZOOM,
              MAX_ZOOM,
            ),
          },
        }));
      if (!isSingle && (event.key === 's' || event.key === 'v'))
        onChange((previous) => ({ ...previous, mode: event.key === 's' ? 'split' : 'side' }));
      if (!isSingle && event.key === 'x') onSwap();
      if (event.key === 'f') void toggleFullscreen();
      if (event.key === '?' && !comparisonFullscreen) onHelp();
      if (event.key.startsWith('Arrow')) {
        const delta = {
          x: event.key === 'ArrowLeft' ? 50 : event.key === 'ArrowRight' ? -50 : 0,
          y: event.key === 'ArrowUp' ? 50 : event.key === 'ArrowDown' ? -50 : 0,
        };
        onChange((previous) => ({
          ...previous,
          view: panBy(
            previous.view,
            delta,
            scaleFor(previous.view, currentPanel, currentBounds, ratio),
          ),
        }));
      }
      if (!isSingle && (event.key === '[' || event.key === ']'))
        onCycleImage(event.key === '[' ? 'previous' : 'next');
    };
    window.addEventListener('keydown', keyboard);
    return () => window.removeEventListener('keydown', keyboard);
  }, [onChange, onSwap, onCycleImage, onHelp, onToggleFullscreen, comparisonFullscreen]);
  const dividerPosition = (clientX: number, edgeTolerance = 0) => {
    const rect = stage.current!.getBoundingClientRect();
    if (clientX <= rect.left + edgeTolerance) return 0;
    if (clientX >= rect.right - edgeTolerance) return 1;
    return (clientX - rect.left) / rect.width;
  };
  const setDivider = (divider: number) => onChange((previous) => ({ ...previous, divider }));
  const moveContacts = (
    before: Point[],
    after: Point[],
    diagnosticEvent: number | undefined,
    diagnosticIds: number[] | undefined,
    input: 'pointer' | 'touch',
  ) => {
    if (!before.length || !after.length) return;
    if (after.length >= 2) {
      const oldDistance = Math.hypot(before[1].x - before[0].x, before[1].y - before[0].y);
      const distance = Math.hypot(after[1].x - after[0].x, after[1].y - after[0].y);
      if (oldDistance < 1) {
        if (gestureDiagnostics?.recording)
          gestureDiagnostics.record('ignored-move', {
            eventId: diagnosticEvent,
            reason: 'short-span',
            oldDistance,
            distance,
          });
        return;
      }
      const midpoint = { x: (after[0].x + after[1].x) / 2, y: (after[0].y + after[1].y) / 2 };
      const oldMidpoint = {
        x: (before[0].x + before[1].x) / 2,
        y: (before[0].y + before[1].y) / 2,
      };
      const rect = stage.current!.getBoundingClientRect();
      // Keep the panel selected when the second contact joined, even across the seam.
      const panelOffset = effectiveSide && pinchRightPanel.current ? panel.width + 1 : 0;
      const localX = midpoint.x - rect.left - panelOffset;
      updateView((view) => {
        const oldScale = scaleFor(view, panel, bounds, dpr);
        const nextView = pinchAt(
          view,
          oldScale,
          (oldScale * dpr * distance) / oldDistance,
          {
            x: oldMidpoint.x - rect.left - panelOffset - panel.width / 2,
            y: oldMidpoint.y - rect.top - panel.height / 2,
          },
          { x: localX - panel.width / 2, y: midpoint.y - rect.top - panel.height / 2 },
          dpr,
          panel,
          { x: rect.left + panelOffset, y: rect.top },
        );
        if (gestureDiagnostics?.recording)
          gestureDiagnostics.record('calculation', {
            eventId: diagnosticEvent,
            source: 'pinch',
            input,
            before: view,
            after: nextView,
            oldScale,
            requestedZoom: (oldScale * dpr * distance) / oldDistance,
            oldDistance,
            distance,
            ratio: distance / oldDistance,
            oldMidpoint,
            midpoint,
            beforePointers: before,
            afterPointers: after,
            pointerIds: diagnosticIds,
            panelOffset,
            dpr,
            panel: { ...panel },
            stageRect: { x: rect.left, y: rect.top, width: rect.width, height: rect.height },
          });
        return nextView;
      });
    } else
      updateView((view) => {
        const currentScale = scaleFor(view, panel, bounds, dpr);
        const delta = { x: after[0].x - before[0].x, y: after[0].y - before[0].y };
        const nextView = panBy(view, delta, currentScale);
        if (gestureDiagnostics?.recording)
          gestureDiagnostics.record('calculation', {
            eventId: diagnosticEvent,
            source: 'pan',
            input,
            before: view,
            after: nextView,
            oldScale: currentScale,
            delta,
            previousPoint: before[0],
            nextPoint: after[0],
          });
        return nextView;
      });
  };
  const nativeTouches = (
    event: ReactTouchEvent<HTMLDivElement>,
    phase: 'start' | 'move' | 'end',
  ) => {
    const previous = touchContacts.current;
    if (phase !== 'start' && previous.size === 0) return;
    const eligible = Array.from(event.touches).filter(
      (contact) =>
        contact.target instanceof Element &&
        event.currentTarget.contains(contact.target) &&
        !contact.target.closest('button'),
    );
    if (
      phase === 'start' &&
      previous.size === 0 &&
      (eligible.length === 0 ||
        (eligible.length === 1 && (eligible[0].target as Element).closest('[role="slider"]')))
    )
      return;
    const next = snapshotContacts(
      previous,
      eligible.map((contact) => ({
        id: contact.identifier,
        x: contact.clientX,
        y: contact.clientY,
      })),
    );
    nativeTouchSeen.current = true;
    if (phase === 'start' && previous.size === 0) touchPinch.current = false;
    const previousPair = [...previous.keys()].slice(0, 2),
      nextPair = [...next.keys()].slice(0, 2);
    const pairChanged =
      previousPair.length !== nextPair.length ||
      previousPair.some((id, index) => id !== nextPair[index]);
    touchContacts.current = next;
    if (next.size < 2) pinchRightPanel.current = null;
    else {
      touchPinch.current = true;
      if (pairChanged) {
        const [first, second] = [...next.values()];
        const rect = event.currentTarget.getBoundingClientRect();
        pinchRightPanel.current =
          effectiveSide && (first.x + second.x) / 2 - rect.left > panel.width;
      }
    }
    const diagnosticEvent = gestureDiagnostics?.eventId(event.nativeEvent);
    if (gestureDiagnostics?.recording)
      gestureDiagnostics.record('touch-snapshot-handler', {
        eventId: diagnosticEvent,
        phase,
        pairChanged,
        ...diagnosticPointers(),
      });
    // Only move on a complete, stable-identity frame. Contact changes rebase without motion.
    if (phase === 'move' && sameContacts(previous, next) && !samePositions(previous, next))
      moveContacts(
        [...previous.values()],
        [...next.values()],
        diagnosticEvent,
        gestureDiagnostics?.recording ? [...next.keys()] : undefined,
        'touch',
      );
    if (next.size === 0) {
      for (const [id, point] of [...pointers.current])
        if (point.pointerType === 'touch') endPointer(id, 'touch-ended');
    }
    setPanning(
      next.size > 0 ||
        [...pointers.current.values()].some((point) => point.pointerType !== 'touch'),
    );
  };
  const layer = (side: 'A' | 'B') => {
    const displayImage = side === 'A' ? displayA : displayB;
    const pendingImage = side === 'A' ? pendingA : pendingB;
    const nodes: ReactNode[] = [];

    if (displayImage) {
      const panelOffset = displayEffectiveSide && side === 'B' ? displayPanel.width + 1 : 0;
      const origin = originFor(displayConfig.view, displayPanel, displayScale, dpr, {
        x: size.x + panelOffset,
        y: size.y,
      });
      const rendered = side === 'A' ? displayA : displayAlignedB;
      const width = rendered.width * displayScale;
      const height = rendered.height * displayScale;
      const pixelated = displayConfig.view.zoom !== null && displayConfig.view.zoom >= 1;
      if (side === 'B' && displayRelativeScale !== 1 && Math.max(width, height) > 1_000_000) {
        nodes.push(
          <ViewportImage
            key={`viewport:${displayImage.url}`}
            image={displayImage}
            origin={origin}
            scale={displayScale * displayRelativeScale}
            panel={displayPanel}
            panelOffset={panelOffset}
            dpr={dpr}
            pixelated={pixelated}
            decodedImage={decodedImages.current.get(displayImage.url)}
            onError={onImageError}
          />,
        );
      } else {
        nodes.push(
          <img
            key={displayImage.url}
            className="comparison-image"
            data-testid={`image-${side}`}
            src={displayImage.url}
            decoding="sync"
            onError={onImageError}
            alt={displayImage.label}
            draggable={false}
            width={displayImage.width}
            height={displayImage.height}
            style={{
              left: 0,
              top: 0,
              transform: `translate(${origin.x + panelOffset}px, ${origin.y}px)`,
              width,
              height,
              imageRendering: pixelated ? 'pixelated' : 'auto',
            }}
          />,
        );
      }
    }

    if (pendingImage) {
      const panelOffset = effectiveSide && side === 'B' ? panel.width + 1 : 0;
      const origin = originFor(config.view, panel, scale, dpr, {
        x: size.x + panelOffset,
        y: size.y,
      });
      const rendered = side === 'A' ? a : alignedB;
      const width = rendered.width * scale;
      const height = rendered.height * scale;
      const pixelated = config.view.zoom !== null && config.view.zoom >= 1;
      const oversized = side === 'B' && relativeScale !== 1 && Math.max(width, height) > 1_000_000;
      nodes.push(
        <img
          key={pendingImage.url}
          ref={side === 'A' ? stagingA : stagingB}
          className="comparison-image-staging"
          aria-hidden="true"
          src={pendingImage.url}
          decoding="async"
          alt=""
          draggable={false}
          width={pendingImage.width}
          height={pendingImage.height}
          style={{
            left: 0,
            top: 0,
            transform: oversized
              ? undefined
              : `translate(${origin.x + panelOffset}px, ${origin.y}px)`,
            width: oversized ? pendingImage.width : width,
            height: oversized ? pendingImage.height : height,
            imageRendering: pixelated ? 'pixelated' : 'auto',
          }}
        />,
      );
    }

    return nodes;
  };
  // Remount the trigger when the edge-to-edge layout changes so fullscreen exit can restore focus.
  const defaultFullscreenButton = (
    <button
      key={presentation.edgeToEdge ? 'edge-to-edge' : 'inset'}
      ref={fullscreenTrigger}
      className={presentation.edgeToEdge ? 'icon-button fullscreen-button' : 'icon-button'}
      aria-label={(fullscreenOverride ?? fullscreen) ? 'Exit fullscreen' : 'Enter fullscreen'}
      title="Fullscreen (F)"
      onClick={() => void toggleFullscreen()}
    >
      {(fullscreenOverride ?? fullscreen) ? <Shrink size={16} /> : <Expand size={16} />}
    </button>
  );
  const fullscreenButton = renderFullscreenControl
    ? renderFullscreenControl(defaultFullscreenButton)
    : defaultFullscreenButton;
  return (
    <div className="viewer-content">
      <div
        ref={stage}
        className={`stage ${panning ? 'panning' : ''}`}
        data-testid="stage"
        data-scale={displayScale}
        data-zoom={displayConfig.view.zoom ?? 'fit'}
        style={
          !displaySingleImage && displayConfig.mode === 'split'
            ? ({ '--split-position': `${displayConfig.divider * 100}%` } as CSSProperties)
            : undefined
        }
        tabIndex={0}
        aria-label="Image comparison. Drag to pan, scroll to zoom."
        onDragStartCapture={(event) => event.preventDefault()}
        onDoubleClick={(event) => {
          if (gestureDiagnostics?.recording)
            gestureDiagnostics.record('double-click-handler', {
              eventId: gestureDiagnostics.eventId(event.nativeEvent),
              ignored: touchPinch.current,
              currentView: config.view,
              requestedZoom: config.view.zoom === 1 ? null : 1,
            });
          // Some input sequences can emit a compatibility double-click after touch-up.
          if (!touchPinch.current) setZoom(config.view.zoom === 1 ? null : 1);
        }}
        onPointerDown={(event) => {
          if (event.button !== 0 || (event.target as HTMLElement).closest('button,[role=slider]'))
            return;
          // Pointer capture does not suppress native selection or selection dragging.
          event.preventDefault();
          event.currentTarget.focus({ preventScroll: true });
          stage.current!.setPointerCapture(event.pointerId);
          if (pointers.current.size === 0 && touchContacts.current.size === 0)
            touchPinch.current = false;
          pointers.current.set(event.pointerId, {
            x: event.clientX,
            y: event.clientY,
            pointerType: event.pointerType,
          });
          if (
            pointers.current.size === 2 &&
            !(event.pointerType === 'touch' && nativeTouchSeen.current)
          ) {
            touchPinch.current = true;
            const [first, second] = [...pointers.current.values()];
            const rect = event.currentTarget.getBoundingClientRect();
            pinchRightPanel.current =
              effectiveSide && (first.x + second.x) / 2 - rect.left > panel.width;
          }
          if (gestureDiagnostics?.recording)
            gestureDiagnostics.record('pointer-down-handler', {
              eventId: gestureDiagnostics.eventId(event.nativeEvent),
              ...diagnosticPointers(),
            });
          setPanning(true);
        }}
        onPointerMove={(event) => {
          const diagnosticEvent = gestureDiagnostics?.eventId(event.nativeEvent);
          const old = pointers.current.get(event.pointerId);
          if (!old) {
            if (gestureDiagnostics?.recording)
              gestureDiagnostics.record('ignored-move', {
                eventId: diagnosticEvent,
                reason: 'untracked-pointer',
                pointerId: event.pointerId,
              });
            return;
          }
          if (
            !event.currentTarget.hasPointerCapture(event.pointerId) ||
            (event.pointerType === 'mouse' && (event.buttons & 1) === 0)
          ) {
            if (gestureDiagnostics?.recording)
              gestureDiagnostics.record('ignored-move', {
                eventId: diagnosticEvent,
                reason: 'capture-or-buttons',
                pointerId: event.pointerId,
                captured: event.currentTarget.hasPointerCapture(event.pointerId),
                buttons: event.buttons,
              });
            endPointer(event.pointerId, 'capture-or-buttons');
            return;
          }
          const before = [...pointers.current.values()];
          const diagnosticIds = gestureDiagnostics?.recording
            ? [...pointers.current.keys()]
            : undefined;
          const next = { x: event.clientX, y: event.clientY, pointerType: event.pointerType };
          pointers.current.set(event.pointerId, next);
          if (event.pointerType === 'touch' && nativeTouchSeen.current) {
            if (gestureDiagnostics?.recording)
              gestureDiagnostics.record('pointer-observation', {
                eventId: diagnosticEvent,
                reason: 'touch-snapshot-owns-motion',
                pointerId: event.pointerId,
              });
            return;
          }
          moveContacts(
            before,
            [...pointers.current.values()],
            diagnosticEvent,
            diagnosticIds,
            'pointer',
          );
        }}
        onTouchStart={(event) => nativeTouches(event, 'start')}
        onTouchMove={(event) => nativeTouches(event, 'move')}
        onTouchEnd={(event) => nativeTouches(event, 'end')}
        onTouchCancel={(event) => nativeTouches(event, 'end')}
        onPointerUp={(event) => endPointer(event.pointerId)}
        onPointerCancel={(event) => endPointer(event.pointerId, 'pointercancel')}
        onLostPointerCapture={(event) => {
          if (event.target === event.currentTarget)
            endPointer(event.pointerId, 'lostpointercapture');
        }}
      >
        {!displayEffectiveSide ? (
          <>
            <div
              className="image-panel split-layer"
              style={
                displayB
                  ? { clipPath: 'inset(0 calc(100% - var(--split-position)) 0 0)' }
                  : undefined
              }
            >
              {layer('A')}
            </div>
            {(displayB || pendingB) && (
              <div
                className="image-panel split-layer"
                style={
                  displayB
                    ? { clipPath: 'inset(0 0 0 var(--split-position))' }
                    : { visibility: 'hidden', pointerEvents: 'none' }
                }
              >
                {layer('B')}
              </div>
            )}
            {displayB && (
              <div
                className="divider"
                role="slider"
                aria-label="Comparison divider"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={Math.round(displayConfig.divider * 100)}
                tabIndex={0}
                onPointerDown={(event) => {
                  if (event.pointerType === 'touch' && touchContacts.current.size > 0) {
                    event.preventDefault();
                    event.stopPropagation();
                    return;
                  }
                  if (
                    event.button !== 0 ||
                    (dividerDrag.current &&
                      event.currentTarget.hasPointerCapture(dividerDrag.current.pointer))
                  )
                    return;
                  event.preventDefault();
                  event.stopPropagation();
                  // Keep pointer gestures in the viewer; Tab gives the slider keyboard focus.
                  stage.current?.focus({ preventScroll: true });
                  event.currentTarget.setPointerCapture(event.pointerId);
                  const grab = dividerPosition(event.clientX);
                  const onHandle = (event.target as Element).closest('.divider-handle');
                  dividerDrag.current = {
                    pointer: event.pointerId,
                    grab,
                    split: onHandle ? config.divider : grab,
                  };
                  if (!onHandle) setDivider(grab);
                }}
                onPointerMove={(event) => {
                  if (event.pointerType === 'touch' && touchContacts.current.size > 0) return;
                  if (event.pointerType === 'mouse' && (event.buttons & 1) === 0) {
                    if (event.currentTarget.hasPointerCapture(event.pointerId))
                      event.currentTarget.releasePointerCapture(event.pointerId);
                    return;
                  }
                  const drag = dividerDrag.current;
                  if (
                    drag?.pointer !== event.pointerId ||
                    !event.currentTarget.hasPointerCapture(event.pointerId)
                  )
                    return;
                  // Touch can reach the final physical pixel without reporting the outer edge.
                  const position = dividerPosition(
                    event.clientX,
                    event.pointerType === 'touch' ? 1 / dpr : 0,
                  );
                  // Interpolate from the grab point to either edge so an off-center grip
                  // preserves the initial split and can still reach both endpoints.
                  if (position === 0 || position === 1) setDivider(position);
                  else if (position < drag.grab) setDivider((position / drag.grab) * drag.split);
                  else if (position > drag.grab)
                    setDivider(1 - ((1 - position) / (1 - drag.grab)) * (1 - drag.split));
                  else setDivider(drag.split);
                }}
                onLostPointerCapture={(event) => {
                  if (dividerDrag.current?.pointer === event.pointerId) dividerDrag.current = null;
                }}
                onKeyDown={(event) => {
                  if (['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) {
                    event.preventDefault();
                    event.stopPropagation();
                    onChange((previous) => ({
                      ...previous,
                      divider:
                        event.key === 'Home'
                          ? 0
                          : event.key === 'End'
                            ? 1
                            : clamp(
                                previous.divider +
                                  (event.key === 'ArrowLeft' ? -0.01 : 0.01) *
                                    (event.shiftKey ? 10 : 1),
                                0,
                                1,
                              ),
                    }));
                  }
                }}
              >
                <span className="divider-handle" aria-hidden="true">
                  <ChevronLeft size={16} />
                  <ChevronRight size={16} />
                </span>
              </div>
            )}
          </>
        ) : (
          <div className="side-panels">
            <div
              className="image-panel side-layer"
              style={{ clipPath: `inset(0 ${((displayPanel.width + 1) / size.width) * 100}% 0 0)` }}
            >
              {layer('A')}
            </div>
            <div
              className="image-panel side-layer"
              style={{ clipPath: `inset(0 0 0 ${((displayPanel.width + 1) / size.width) * 100}%)` }}
            >
              {layer('B')}
            </div>
          </div>
        )}
        <span className="image-badge badge-a">
          <b>A</b>
          {displayA.label}
        </span>
        {displayB && (
          <span className="image-badge badge-b">
            <b>B</b>
            {displayB.label}
          </span>
        )}
        <div className="inspection-toolbar" onDoubleClick={(event) => event.stopPropagation()}>
          <button
            className={displayConfig.view.zoom === null ? 'selected' : ''}
            onClick={() => setZoom(null)}
            title={displaySingleImage ? 'Fit image (0)' : 'Fit both images (0)'}
          >
            Fit
          </button>
          {!compactZoom &&
            [1, 2, 4].map((zoom) => (
              <button
                key={zoom}
                className={displayConfig.view.zoom === zoom ? 'selected' : undefined}
                onClick={() => setZoom(zoom)}
                title={
                  displayRelativeScale !== 1
                    ? `${scaledZoom(zoom)} (${zoom})`
                    : zoom === 1
                      ? 'One source pixel per physical screen pixel (1)'
                      : `${zoom * 100}% source-pixel zoom (${zoom})`
                }
              >
                {zoom * 100}%
              </button>
            ))}
          {presentation.phone && !comparisonFullscreen && (
            <PhoneZoomMenu
              zoom={displayConfig.view.zoom}
              description={zoomDescription}
              onZoom={setZoom}
              onOpenChange={onPhonePopoverChange}
            />
          )}
          {compactZoom && !presentation.phone && (
            <select
              className="compact-zoom-select"
              aria-label="Zoom preset"
              aria-describedby={zoomDescription ? 'comparison-zoom-description' : undefined}
              title={zoomDescription}
              onPointerDown={(event) => event.stopPropagation()}
              onTouchStart={(event) => event.stopPropagation()}
              value={
                displayConfig.view.zoom !== null && [1, 2, 4].includes(displayConfig.view.zoom)
                  ? displayConfig.view.zoom
                  : ''
              }
              onChange={(event) => setZoom(Number(event.target.value))}
              onDoubleClick={(event) => event.stopPropagation()}
            >
              <option value="" disabled>
                {displayConfig.view.zoom === null
                  ? 'Fit'
                  : `${Math.round(displayConfig.view.zoom * 100)}%`}
              </option>
              <option value="1">100%</option>
              <option value="2">200%</option>
              <option value="4">400%</option>
            </select>
          )}
          {!compactZoom && <span className="toolbar-separator" />}
          <button
            className="icon-button"
            aria-label="Zoom out"
            onClick={() => setZoom(clamp((scale * dpr) / 1.25, MIN_ZOOM, MAX_ZOOM))}
          >
            <Minus size={15} />
          </button>
          {!compactZoom && (
            <output
              className="zoom-readout"
              aria-label="Current zoom"
              title={zoomDescription}
              aria-describedby={zoomDescription ? 'comparison-zoom-description' : undefined}
            >
              {displayConfig.view.zoom === null
                ? `${Math.round(displayScale * dpr * 100)}% fit${zoomDescription ? ' · A' : ''}`
                : `${Math.round(displayConfig.view.zoom * 100)}%${zoomDescription ? ' · A' : displayConfig.view.zoom === 1 ? ' · 1:1' : ''}`}
            </output>
          )}
          {zoomDescription && (
            <span id="comparison-zoom-description" className="sr-only">
              {zoomDescription}
            </span>
          )}
          <button
            className="icon-button"
            aria-label="Zoom in"
            onClick={() => setZoom(clamp(scale * dpr * 1.25, MIN_ZOOM, MAX_ZOOM))}
          >
            <Plus size={15} />
          </button>
          {!compactZoom && <span className="toolbar-separator" />}
          {!fullscreenAtEnd && fullscreenButton}
          <button
            className="icon-button"
            aria-label="Comparison details"
            title="Comparison details"
            onClick={onMetadata}
          >
            <Info size={16} />
          </button>
          {!presentation.phone && (
            <button
              className="icon-button"
              aria-label="Keyboard shortcuts"
              title="Keyboard shortcuts (?)"
              onClick={onHelp}
            >
              <Keyboard size={17} />
            </button>
          )}
          {fullscreenAtEnd && fullscreenButton}
        </div>
        {comparisonFullscreen && (
          <button
            className="minimalist-exit"
            aria-label={minimalistExitLabel}
            title={minimalistExitLabel}
            onClick={() => void toggleFullscreen()}
            onDoubleClick={(event) => event.stopPropagation()}
          >
            <Shrink size={20} />
          </button>
        )}
      </div>
    </div>
  );
}
