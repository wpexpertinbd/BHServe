import { useEffect, useRef, useState } from "react";
import type { Notice } from "./notices";
import { useStore } from "./store";

/** Runs a form's work while the form stays open: it closes only when the work succeeded, so nothing
 *  typed is lost. Closed by the user meanwhile, the work goes on and its error shows on the page. */
export function useFormRun(onClose: () => void) {
  const s = useStore();
  const [state, setState] = useState<"idle" | "running" | "failed">("idle");
  const [before, setBefore] = useState<Notice[]>([]);
  const open = useRef(true);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => { open.current = true; return () => { open.current = false; }; }, []);

  const run = async (work: () => Promise<boolean>) => {
    setBefore(s.errors);
    setState("running");
    const ok = await work();
    if (!open.current) return;
    if (ok) close.current();
    else setState("failed");
  };
  const why = s.errors.filter((e) => !e.warn && !before.includes(e)).map((e) => e.text).join("\n");
  return {
    run,
    running: state === "running",
    problem: state === "failed" ? why || "It did not finish. Check the choices and try again." : null,
  };
}
