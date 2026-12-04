import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from 'react';

export function ScrollableUploadList({
  listRef,
  customScrollbar,
  children,
}: {
  listRef: RefObject<HTMLDivElement | null>;
  customScrollbar: boolean;
  children: ReactNode;
}) {
  const trackRef = useRef<HTMLDivElement>(null);
  const thumbRef = useRef<HTMLDivElement>(null);
  const [overflowing, setOverflowing] = useState(false);

  const sync = useCallback(() => {
    const list = listRef.current;
    if (!customScrollbar || !list) {
      setOverflowing(false);
      return;
    }
    const { scrollTop, scrollHeight, clientHeight } = list;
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
  }, [customScrollbar, listRef]);

  useLayoutEffect(() => {
    const list = listRef.current;
    if (!customScrollbar || !list) {
      setOverflowing(false);
      return;
    }
    const frame = requestAnimationFrame(sync);
    const resize = new ResizeObserver(sync);
    const observeAll = () => {
      resize.disconnect();
      resize.observe(list);
      for (const child of Array.from(list.children)) resize.observe(child);
      if (trackRef.current) resize.observe(trackRef.current);
    };
    observeAll();
    const mutations = new MutationObserver(() => {
      observeAll();
      sync();
    });
    mutations.observe(list, { childList: true, subtree: true });
    window.addEventListener('resize', sync);
    sync();
    return () => {
      cancelAnimationFrame(frame);
      resize.disconnect();
      mutations.disconnect();
      window.removeEventListener('resize', sync);
    };
  }, [customScrollbar, listRef, overflowing, sync]);

  if (!customScrollbar) {
    return (
      <div className="upload-list" ref={listRef}>
        {children}
      </div>
    );
  }

  return (
    <div className={`upload-list-shell${overflowing ? ' is-scrollable' : ''}`}>
      <div className="upload-list custom-scroll-list" ref={listRef} onScroll={sync}>
        {children}
      </div>
      {overflowing && (
        <div
          ref={trackRef}
          className="upload-list-scrollbar"
          aria-hidden="true"
          data-testid="upload-list-scrollbar"
        >
          <div
            ref={thumbRef}
            className="upload-list-scrollbar-thumb"
            data-testid="upload-list-scrollbar-thumb"
          />
        </div>
      )}
    </div>
  );
}
