import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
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
  const [overflowing, setOverflowing] = useState(false);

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
          className={scrollbarClassName}
          aria-hidden="true"
          data-testid={scrollbarTestId}
        >
          <div ref={thumbRef} className={thumbClassName} data-testid={thumbTestId} />
        </div>
      )}
    </div>
  );
}
