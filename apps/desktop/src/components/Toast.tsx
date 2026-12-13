import { AlertTriangle, Check, Info, X } from 'lucide-react';
import { useAppStore } from '../store/useAppStore';

export function Toast() {
  const toast = useAppStore((s) => s.toast);
  const dismissToast = useAppStore((s) => s.dismissToast);

  if (!toast) return null;

  const iconColor =
    toast.tone === 'ok'
      ? 'var(--ok)'
      : toast.tone === 'wa'
        ? 'var(--wa)'
        : toast.tone === 'er'
          ? 'var(--er)'
          : 'var(--ac2)';

  return (
    <div
      className="fixed left-1/2 bottom-7 -translate-x-1/2 z-[60] sf-pop-in"
      role="status"
      aria-live="polite"
    >
      <div
        className="sf-popover px-4 min-h-[44px] py-2 flex items-center gap-2.5 max-w-[600px]"
        style={{ background: 'var(--s2)' }}
      >
        {toast.tone === 'ok' ? (
          <Check size={15} style={{ color: iconColor }} className="flex-none" />
        ) : toast.tone === 'wa' || toast.tone === 'er' ? (
          <AlertTriangle size={15} style={{ color: iconColor }} className="flex-none" />
        ) : (
          <Info size={15} style={{ color: iconColor }} className="flex-none" />
        )}
        <span className="text-[13px]">{toast.text}</span>
        {toast.actionLabel && toast.onAction && (
          <button
            type="button"
            className="sf-btn sf-btn-ghost h-7 text-[12px] ml-1"
            onClick={() => {
              toast.onAction?.();
              dismissToast();
            }}
          >
            {toast.actionLabel}
          </button>
        )}
        <button
          type="button"
          className="sf-ib w-6 h-6 ml-1"
          aria-label="关闭提示"
          onClick={dismissToast}
        >
          <X size={13} />
        </button>
      </div>
    </div>
  );
}
