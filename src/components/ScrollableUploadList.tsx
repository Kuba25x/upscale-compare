import type { ReactNode, RefObject } from 'react';
import { CustomScrollArea } from './CustomScrollArea';

export function ScrollableUploadList({
  listRef,
  customScrollbar,
  children,
}: {
  listRef: RefObject<HTMLDivElement | null>;
  customScrollbar: boolean;
  children: ReactNode;
}) {
  return (
    <CustomScrollArea
      containerRef={listRef}
      customScrollbar={customScrollbar}
      className="upload-list"
      shellClassName="upload-list-shell"
      scrollbarClassName="upload-list-scrollbar"
      thumbClassName="upload-list-scrollbar-thumb"
      scrollbarTestId="upload-list-scrollbar"
      thumbTestId="upload-list-scrollbar-thumb"
    >
      {children}
    </CustomScrollArea>
  );
}
