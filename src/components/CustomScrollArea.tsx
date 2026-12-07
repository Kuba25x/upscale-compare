import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type RefObject,
} from 'react';

export function CustomScrollArea({
  containerRef,
  customScrollbar,
  className,
  shellClassName,
  scrollbarClassName = 'custom-scrollbar-track',
  thumbClassName = 'custom-scrollbar-thumb',
  scrollbarTestId,
  thumbTestId,
  children,
}: {
  containerRef?: RefObject<HTMLDivElement | null>;
  customScrollbar: boolean;
  className: string;
  shellClassName: string;
  scrollbarClassName?: string;
  thumbClassName?: string;
  scrollbarTestId?: string;
  thumbTestId?: string;
  children: ReactNode;
}) {
  const internalRef = useRef<HTMLDivElement>(null);
  const activeRef = containerRef ?? internalRef;
  const trackRef = useRef<HTMLDivElement>(null);
  const thumbRef = useRef<HTMLDivElement>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const [overflowing, setOverflowing] = useState(false);
  const [dragging, setDragging] = useState(false);

  const metrics = useCallback(() => {
    const container = activeRef.current;
    const track = trackRef.current;
    if (!container || !track) return null;
    const { scrollTop, scrollHeight, clientHeight } = container;
    const maxScroll = scrollHeight - clientHeight;
    const trackHeight = track.clientHeight;
    if (maxScroll <= 1 || clientHeight <= 0 || trackHeight <= 0) return null;
    const thumbHeight = Math.max(
      28,
      Math.min(trackHeight, (clientHeight / scrollHeight) * trackHeight),
    );
    const maxThumbTop = Math.max(0, trackHeight - thumbHeight);
    return { container, track, scrollTop, maxScroll, trackHeight, thumbHeight, maxThumbTop };
  }, [activeRef]);

  const sync = useCallback(() => {
    const container = activeRef.current;
    if (!customScrollbar || !container) {
      setOverflowing(false);
      return;
    }
    const { scrollTop, scrollHeight, clientHeight } = container;
    const maxScroll = scrollHeight - clientHeight;
    const nextOverflow = maxScroll > 1 && clientHeight > 0;
    setOverflowing((previous) => (previous === nextOverflow ? previous : nextOverflow));
    const track = trackRef.current;
    const thumb = thumbRef.current;
    if (!nextOverflow || !track || !thumb) return;
    const trackHeight = track.clientHeight;
    if (trackHeight <= 0) return;
    const thumbHeight = Math.max(
      28,
      Math.min(trackHeight, (clientHeight / scrollHeight) * trackHeight),
    );
    const maxThumbTop = Math.max(0, trackHeight - thumbHeight);
    const ratio = Math.min(1, Math.max(0, scrollTop / maxScroll));
    thumb.style.height = `${thumbHeight}px`;
    thumb.style.transform = `translate3d(0, ${ratio * maxThumbTop}px, 0)`;
  }, [activeRef, customScrollbar]);

  const startDrag = useCallback(
    (startY: number, startScrollTop: number, pointerId: number, captureTarget: HTMLDivElement) => {
      dragCleanupRef.current?.();
      setDragging(true);
      try {
        captureTarget.setPointerCapture(pointerId);
      } catch {
        // Synthetic or unsupported pointer capture still works via window listeners.
      }
      const onMove = (moveEvent: PointerEvent) => {
        const current = metrics();
        if (!current || current.maxThumbTop <= 0) return;
        moveEvent.preventDefault();
        const deltaY = moveEvent.clientY - startY;
        const nextTop = startScrollTop + (deltaY / current.maxThumbTop) * current.maxScroll;
        current.container.scrollTop = Math.min(current.maxScroll, Math.max(0, nextTop));
      };
      const finish = () => {
        window.removeEventListener('pointermove', onMove);
        window.removeEventListener('pointerup', finish);
        window.removeEventListener('pointercancel', finish);
        try {
          if (captureTarget.hasPointerCapture(pointerId)) {
            captureTarget.releasePointerCapture(pointerId);
          }
        } catch {
          // Ignore if capture was already released.
        }
        dragCleanupRef.current = null;
        setDragging(false);
      };
      dragCleanupRef.current = finish;
      window.addEventListener('pointermove', onMove, { passive: false });
      window.addEventListener('pointerup', finish);
      window.addEventListener('pointercancel', finish);
    },
    [metrics],
  );

  const onTrackPointerDown = useCallback(
    (event: ReactPointerEvent<HTMLDivElement>) => {
      if (event.button !== 0) return;
      const current = metrics();
      if (!current) return;
      event.preventDefault();
      event.stopPropagation();
      const thumb = thumbRef.current;
      const isThumb =
        thumb !== null && (event.target === thumb || thumb.contains(event.target as Node));
      if (isThumb) {
        startDrag(event.clientY, current.scrollTop, event.pointerId, event.currentTarget);
        return;
      }
      const trackRect = current.track.getBoundingClientRect();
      const clickY = event.clientY - trackRect.top;
      const targetThumbTop = Math.min(
        current.maxThumbTop,
        Math.max(0, clickY - current.thumbHeight / 2),
      );
      const nextScrollTop =
        current.maxThumbTop > 0 ? (targetThumbTop / current.maxThumbTop) * current.maxScroll : 0;
      current.container.scrollTop = nextScrollTop;
      startDrag(event.clientY, nextScrollTop, event.pointerId, event.currentTarget);
    },
    [metrics, startDrag],
  );

  useEffect(() => () => dragCleanupRef.current?.(), []);

  useLayoutEffect(() => {
    const container = activeRef.current;
    if (!customScrollbar || !container) {
      setOverflowing(false);
      return;
    }
    const frame = requestAnimationFrame(sync);
    const resize = new ResizeObserver(sync);
    const observeAll = () => {
      resize.disconnect();
      resize.observe(container);
      for (const child of Array.from(container.children)) resize.observe(child);
      if (trackRef.current) resize.observe(trackRef.current);
    };
    observeAll();
    const mutations = new MutationObserver(() => {
      observeAll();
      sync();
    });
    mutations.observe(container, { childList: true, subtree: true });
    const viewport = window.visualViewport;
    window.addEventListener('resize', sync);
    viewport?.addEventListener('resize', sync);
    sync();
    return () => {
      cancelAnimationFrame(frame);
      resize.disconnect();
      mutations.disconnect();
      window.removeEventListener('resize', sync);
      viewport?.removeEventListener('resize', sync);
    };
  }, [activeRef, customScrollbar, overflowing, sync]);

  if (!customScrollbar) {
    return (
      <div className={className} ref={activeRef}>
        {children}
      </div>
    );
  }

  return (
    <div className={`${shellClassName}${overflowing ? ' is-scrollable' : ''}`}>
      <div className={`${className} custom-scroll-list`} ref={activeRef} onScroll={sync}>
        {children}
      </div>
      {overflowing && (
        <div
          ref={trackRef}
          className={`${scrollbarClassName}${dragging ? ' is-dragging' : ''}`}
          aria-hidden="true"
          data-testid={scrollbarTestId}
          onPointerDown={onTrackPointerDown}
        >
          <div ref={thumbRef} className={thumbClassName} data-testid={thumbTestId} />
        </div>
      )}
    </div>
  );
}
