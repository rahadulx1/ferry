import { useEffect, useRef, type ReactNode } from "react";
import { useT } from "../i18n";

export function Modal(props: {
  title: string;
  onClose(): void;
  children: ReactNode;
  footer?: ReactNode;
  width?: string;
  testId?: string;
}) {
  const { t } = useT();
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current?.focus();
  }, []);
  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/40" role="presentation">
      <div
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-label={props.title}
        data-testid={props.testId}
        tabIndex={-1}
        className={`flex max-h-[90vh] flex-col rounded-lg border border-line bg-raised shadow-xl ${props.width ?? "w-[520px]"} max-w-[96vw]`}
      >
        <div className="flex items-center justify-between border-b border-line px-4 py-2.5">
          <h2 className="text-sm font-semibold">{props.title}</h2>
          <button className="px-1 text-muted hover:text-fg" aria-label={t("common.close")} onClick={props.onClose}>
            ×
          </button>
        </div>
        <div className="overflow-auto p-4">{props.children}</div>
        {props.footer && <div className="flex justify-end gap-2 border-t border-line px-4 py-2.5">{props.footer}</div>}
      </div>
    </div>
  );
}

export function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: string }) {
  return (
    <label className="mb-3 block">
      <span className="mb-1 block text-xs text-muted">{label}</span>
      {children}
      {hint && <span className="mt-1 block text-xs text-muted">{hint}</span>}
    </label>
  );
}
