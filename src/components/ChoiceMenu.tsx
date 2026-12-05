import type { ReactNode, Ref } from 'react';
import { ChevronDown } from 'lucide-react';
import { CustomScrollArea } from './CustomScrollArea';
import { useAnchoredPopover, type PopoverChange } from './useAnchoredPopover';

type FocusTarget = 'first' | 'last' | 'selected';

export function ChoiceMenu<T extends string | number = number>({
  id,
  label,
  menuLabel,
  value,
  valueDescription,
  valueRef,
  badge,
  choices,
  selected,
  triggerClass,
  menuClass,
  onSelect,
  onOpenChange,
  placement = 'above',
  disabled = false,
  focusOnPointer = false,
  customScrollbar = false,
}: {
  id?: string;
  label: string;
  menuLabel: string;
  value: ReactNode;
  valueDescription?: string;
  valueRef?: Ref<HTMLSpanElement>;
  badge?: ReactNode;
  choices: { value: T; label: string }[];
  selected: T | null;
  triggerClass: string;
  menuClass: string;
  onSelect: (value: T) => void;
  onOpenChange?: PopoverChange;
  placement?: 'above' | 'below';
  disabled?: boolean;
  focusOnPointer?: boolean;
  customScrollbar?: boolean;
}) {
  const { isOpen, dismiss, focusWhenOpen, triggerProps, popupProps } = useAnchoredPopover(
    placement,
    onOpenChange,
    !disabled,
  );
  const valueId = `${popupProps.id}-value`;
  const items = choices.map(({ value, label }) => (
    <button
      key={value}
      type="button"
      role="menuitemradio"
      aria-checked={selected === value}
      tabIndex={-1}
      onClick={(event) => {
        dismiss(focusOnPointer || event.detail === 0);
        onSelect(value);
      }}
    >
      <span>{label}</span>
    </button>
  ));

  return (
    <>
      <button
        {...triggerProps}
        id={id}
        type="button"
        disabled={disabled}
        className={triggerClass}
        aria-label={label}
        aria-describedby={valueDescription ? `${valueId} ${valueId}-description` : valueId}
        title={valueDescription}
        aria-haspopup="menu"
        onClick={(event) => {
          if (!isOpen())
            focusWhenOpen((popup) => {
              if (focusOnPointer || event.detail === 0) focusItem(popup, 'selected');
              else
                popup
                  .querySelector<HTMLButtonElement>('[aria-checked="true"]')
                  ?.scrollIntoView({ block: 'nearest' });
            });
        }}
        onKeyDown={(event) => {
          triggerProps.onKeyDown(event);
          if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
          event.preventDefault();
          if (!isOpen()) event.currentTarget.click();
          focusWhenOpen((popup) => focusItem(popup, event.key === 'ArrowDown' ? 'first' : 'last'));
        }}
      >
        {badge}
        <span ref={valueRef} id={valueId} className="choice-menu-value">
          {value}
        </span>
        {valueDescription && (
          <span id={`${valueId}-description`} className="sr-only">
            {valueDescription}
          </span>
        )}
        <ChevronDown size={14} aria-hidden="true" />
      </button>
      <div
        {...popupProps}
        className={`anchored-popover choice-menu${customScrollbar ? ' choice-menu-scrollable' : ''} ${menuClass}`}
        role="menu"
        aria-label={menuLabel}
        onPointerDown={(event) => event.stopPropagation()}
        onTouchStart={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          popupProps.onKeyDown(event);
          if (event.key === 'Home' || event.key === 'End') {
            event.preventDefault();
            focusItem(event.currentTarget, event.key === 'Home' ? 'first' : 'last');
          }
          if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
          event.preventDefault();
          const items = Array.from(event.currentTarget.querySelectorAll('button'));
          const index = items.indexOf(document.activeElement as HTMLButtonElement);
          const step = event.key === 'ArrowDown' ? 1 : -1;
          const next = items[(index + step + items.length) % items.length];
          next?.focus();
          next?.scrollIntoView({ block: 'nearest' });
        }}
      >
        {customScrollbar ? (
          <CustomScrollArea
            customScrollbar
            className="choice-menu-list"
            shellClassName="choice-menu-scroll-shell"
            scrollbarTestId="choice-menu-scrollbar"
            thumbTestId="choice-menu-scrollbar-thumb"
          >
            {items}
          </CustomScrollArea>
        ) : (
          items
        )}
      </div>
    </>
  );
}

function focusItem(menu: HTMLElement, target: FocusTarget) {
  const items = menu.querySelectorAll('button');
  const selected = menu.querySelector<HTMLButtonElement>('[aria-checked="true"]');
  const item =
    target === 'last' ? items[items.length - 1] : (target === 'selected' && selected) || items[0];
  item?.focus();
  item?.scrollIntoView({ block: 'nearest' });
}
