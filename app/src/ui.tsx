// Small shared widgets. NOTE: a Tauri webview's window.confirm() returns TRUE without showing
// anything, so every destructive action goes through <Confirm>, never confirm().
import { useEffect, useLayoutEffect, useRef, type HTMLAttributes, type ReactNode } from "react";

/** Escape closes only the dialog on top: a result shown over a form must not take the form with it. */
const openModals: object[] = [];

export function Modal({ title, children, onClose }: { title: string; children: ReactNode; onClose(): void }) {
  const me = useRef({}).current;
  useEffect(() => {
    openModals.push(me);
    return () => { openModals.splice(openModals.indexOf(me), 1); };
  }, [me]);
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && openModals.at(-1) === me && onClose();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose, me]);
  return (
    <div className="modal-back" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal" role="dialog" aria-modal="true" aria-label={title}>
        <h2>{title}</h2>
        {children}
      </div>
    </div>
  );
}

export function Confirm({ title, body, action, onYes, onNo }: {
  title: string; body?: string; action: string; onYes(): void; onNo(): void;
}) {
  return (
    <Modal title={title} onClose={onNo}>
      {body && <p className="muted">{body}</p>}
      <div className="modal-actions">
        <button className="btn" onClick={onNo}>Cancel</button>
        <button className="btn danger" onClick={() => { onNo(); onYes(); }}>{action}</button>
      </div>
    </Modal>
  );
}

/** Green = working, yellow = there but not running, grey = not installed. */
export const Dot = ({ on, idle }: { on: boolean; idle?: boolean }) => <span className={`dot ${on ? "on" : idle ? "idle" : ""}`} />;

/** The panel of a "…" menu; its parent (.menu-wrap) holds the button. Placed against the WINDOW, so no
 *  list, card or page edge can cut it off: below the button if it fits, else above, else scrolled. */
export function MenuPanel({ className = "", children, ...rest }: HTMLAttributes<HTMLDivElement>) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const place = () => {
      const el = ref.current, anchor = el?.parentElement?.getBoundingClientRect();
      if (!el || !anchor) return;
      const gap = 4, edge = 8;
      const scroll = el.scrollTop;
      el.style.maxHeight = "none";
      const want = el.scrollHeight + 2;
      const below = window.innerHeight - anchor.bottom - gap - edge, above = anchor.top - gap - edge;
      const down = want <= below || below >= above;
      const h = Math.min(want, down ? below : above);
      el.style.maxHeight = `${h}px`;
      el.style.top = `${down ? anchor.bottom + gap : anchor.top - gap - h}px`;
      el.style.left = `${Math.max(edge, Math.min(anchor.right, window.innerWidth - edge) - el.offsetWidth)}px`;
      el.scrollTop = scroll;
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true); // follow the button while the page scrolls
    return () => { window.removeEventListener("resize", place); window.removeEventListener("scroll", place, true); };
  });
  return <div ref={ref} className={`menu ${className}`} {...rest}>{children}</div>;
}
