import { useEffect, useRef, type ReactNode } from "react";

/**
 * A side panel on the native <dialog> element opened with showModal(): the browser traps
 * focus inside it, makes the page behind it inert, closes it on Esc and returns focus to
 * where it was. `onClose` runs however it closes (Esc, the close button, the backdrop).
 */
export function Drawer({
  title,
  subtitle,
  onClose,
  children,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  onClose: () => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    // No cleanup: removing an open dialog from the page ends its modal state, and calling
    // close() here would fire onClose (and close it again) under StrictMode's re-run.
    const d = ref.current;
    if (d && !d.open) d.showModal();
  }, []);

  return (
    // The backdrop click is a mouse shortcut; the keyboard closes the dialog with Esc
    // (native to <dialog>) or the close button, so no key handler is missing.
    // oxlint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/no-noninteractive-element-interactions
    <dialog
      ref={ref}
      className="drawer"
      aria-labelledby="drawer-title"
      onClose={onClose}
      onClick={(e) => {
        // A click on the backdrop lands on the <dialog> itself, outside its content box.
        if (e.target === e.currentTarget) e.currentTarget.close();
      }}
    >
      <div className="drawer-head">
        <div>
          <h2 id="drawer-title">{title}</h2>
          {subtitle && <div className="muted">{subtitle}</div>}
        </div>
        <button className="icon" aria-label="Close" onClick={() => ref.current?.close()}>
          ✕
        </button>
      </div>
      <div className="drawer-body">{children}</div>
    </dialog>
  );
}
