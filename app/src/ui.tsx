// Small shared widgets. NOTE: a Tauri webview's window.confirm() returns TRUE without showing
// anything, so every destructive action goes through <Confirm>, never confirm().
import { useEffect, type ReactNode } from "react";

export function Modal({ title, children, onClose }: { title: string; children: ReactNode; onClose(): void }) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);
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

export const Dot = ({ on }: { on: boolean }) => <span className={`dot ${on ? "on" : ""}`} />;
