import { createContext, useContext, useEffect, useId, useRef, type ReactNode } from 'react';
import { X } from 'lucide-react';
import { CustomScrollArea } from './CustomScrollArea';

export const ModalCustomScrollbarContext = createContext(false);

export function Modal({
  title,
  onClose,
  children,
  busy = false,
  wide = false,
  className = '',
  headerContent,
  footer,
  scrollable = true,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  busy?: boolean;
  wide?: boolean;
  className?: string;
  headerContent?: ReactNode;
  footer?: ReactNode;
  scrollable?: boolean;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const customScrollbar = useContext(ModalCustomScrollbarContext);
  const useUnifiedScroll = scrollable && customScrollbar;

  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);

  return (
    <dialog
      ref={dialog}
      className={`modal${wide ? ' wide' : ''}${useUnifiedScroll ? ' modal-scrollable' : ''}${className ? ` ${className}` : ''}`}
      aria-labelledby={titleId}
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) onClose();
      }}
    >
      <div className="modal-heading">
        <h2 id={titleId}>{title}</h2>
        {headerContent}
        <button aria-label="Close dialog" className="icon-button" disabled={busy} onClick={onClose}>
          <X size={20} />
        </button>
      </div>
      {useUnifiedScroll ? (
        <>
          <CustomScrollArea
            customScrollbar
            className="modal-scroll-content"
            shellClassName="modal-scroll-shell"
            scrollbarClassName="custom-scrollbar-track"
            thumbClassName="custom-scrollbar-thumb"
            scrollbarTestId="modal-scrollbar"
            thumbTestId="modal-scrollbar-thumb"
          >
            {children}
          </CustomScrollArea>
          {footer && <div className="modal-footer">{footer}</div>}
        </>
      ) : (
        <>
          {children}
          {footer}
        </>
      )}
    </dialog>
  );
}
