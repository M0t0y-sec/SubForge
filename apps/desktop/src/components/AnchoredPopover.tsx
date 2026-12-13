import { useLayoutEffect, useState, type ReactNode, type RefObject } from 'react';
import { createPortal } from 'react-dom';

export type PopoverPlacement = 'bottom-start' | 'bottom-end' | 'top-start' | 'top-end';

interface AnchoredPopoverProps {
  open: boolean;
  anchorRef: RefObject<HTMLElement | null>;
  onClose: () => void;
  placement?: PopoverPlacement;
  offset?: number;
  width?: number;
  className?: string;
  children: ReactNode;
}

export function AnchoredPopover({
  open,
  anchorRef,
  onClose,
  placement = 'bottom-start',
  offset = 6,
  width,
  className = '',
  children,
}: AnchoredPopoverProps) {
  const [pos, setPos] = useState<{
    top?: number;
    bottom?: number;
    left: number;
    maxHeight: number;
    ready: boolean;
  }>({
    left: 0,
    maxHeight: 420,
    ready: false,
  });

  useLayoutEffect(() => {
    if (!open) {
      setPos((prev) => (prev.ready ? { left: 0, maxHeight: 420, ready: false } : prev));
      return;
    }

    const updatePosition = () => {
      const anchor = anchorRef.current;
      if (!anchor) return;
      const rect = anchor.getBoundingClientRect();
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const popWidth = width ?? Math.max(rect.width, 220);

      let left =
        placement === 'bottom-end' || placement === 'top-end'
          ? rect.right - popWidth
          : rect.left;
      left = Math.max(12, Math.min(vw - popWidth - 12, left));

      const spaceBelow = vh - rect.bottom - offset - 16;
      const spaceAbove = rect.top - offset - 16;
      const preferTop = placement === 'top-start' || placement === 'top-end';
      const flipToTop = !preferTop && spaceBelow < 360 && spaceAbove > spaceBelow;

      if (preferTop || flipToTop) {
        setPos({
          bottom: Math.max(12, vh - rect.top + offset),
          left,
          maxHeight: Math.max(180, Math.min(480, Math.floor(spaceAbove))),
          ready: true,
        });
      } else {
        setPos({
          top: Math.max(12, rect.bottom + offset),
          left,
          maxHeight: Math.max(180, Math.min(480, Math.floor(spaceBelow))),
          ready: true,
        });
      }
    };

    updatePosition();

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };

    window.addEventListener('resize', updatePosition);
    window.addEventListener('scroll', updatePosition, true);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('resize', updatePosition);
      window.removeEventListener('scroll', updatePosition, true);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [open, anchorRef, placement, offset, width, onClose]);

  if (!open || typeof document === 'undefined') return null;

  return createPortal(
    <>
      <div
        className="fixed inset-0 z-[90]"
        onMouseDown={(e) => {
          e.preventDefault();
          onClose();
        }}
        onClick={(e) => {
          e.stopPropagation();
          onClose();
        }}
      />
      <div
        className={`sf-popover sf-pop-in fixed z-[100] ${className}`}
        style={{
          top: pos.top !== undefined ? `${pos.top}px` : undefined,
          bottom: pos.bottom !== undefined ? `${pos.bottom}px` : undefined,
          left: `${pos.left}px`,
          width: width ? `${width}px` : undefined,
          maxHeight: `${pos.maxHeight}px`,
          overflowY: 'auto',
          visibility: pos.ready ? 'visible' : 'hidden',
        }}
        onClick={(e) => e.stopPropagation()}
      >
        {children}
      </div>
    </>,
    document.body,
  );
}
