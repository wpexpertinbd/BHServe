// Port of LogsView.swift: `logs --list` (JSON array of file names) then `logs <name> <lines>`.
import { useCallback, useEffect, useRef, useState } from "react";
import { useStore } from "../store";
import "./databases.css";
import { Icon } from "../icons";

const MAX_RENDER_LINES = 2000; // never put more than this into the DOM
const LINE_CHOICES = [400, 1000, 2000]; // 400 = AppState.readLog default

export default function Logs() {
  const { query, setError } = useStore();
  const [files, setFiles] = useState<string[]>([]);
  const [listed, setListed] = useState(false);
  const [selected, setSelected] = useState("");
  const [lines, setLines] = useState(400);
  const [content, setContent] = useState("");
  const [loading, setLoading] = useState(false);
  const seq = useRef(0); // drop answers to an older request when the selection changed meanwhile
  const boxRef = useRef<HTMLDivElement>(null);

  // AppState.listLogs
  const listLogs = useCallback(async (): Promise<string[] | null> => {
    try {
      const r = await query(["logs", "--list"]);
      if (!r.ok) return null;
      const list = JSON.parse(r.stdout) as unknown;
      return Array.isArray(list) ? list.filter((x): x is string => typeof x === "string") : [];
    } catch {
      return null; // like Swift's try? — keep the previous list
    }
  }, [query]);

  const refresh = useCallback(async (want: string, n: number) => {
    const id = ++seq.current;
    setLoading(true);
    try {
      const list = await listLogs();
      if (id !== seq.current) return;
      const cur = list ?? files;
      if (list) setFiles(list);
      setListed(true);
      let name = want;
      if (!name || !cur.includes(name)) name = cur[0] ?? "";
      if (name !== want) setSelected(name);
      if (!name) { setContent(""); return; }
      const r = await query(["logs", name, String(n)]);
      if (id !== seq.current) return;
      setContent(r.ok ? r.stdout : "");
      if (!r.ok && r.stderr.trim()) setError(r.stderr.trim());
      // jump to the newest lines
      requestAnimationFrame(() => { const b = boxRef.current; if (b) b.scrollTop = b.scrollHeight; });
    } catch (e) {
      if (id === seq.current) setError(String(e));
    } finally {
      if (id === seq.current) setLoading(false);
    }
  }, [listLogs, query, setError, files]);

  // .task + .onChange(of: selected)
  useEffect(() => { void refresh(selected, lines); }, [selected, lines]); // eslint-disable-line react-hooks/exhaustive-deps

  const all = content.split("\n");
  if (all.length && all[all.length - 1] === "") all.pop();
  const capped = all.length > MAX_RENDER_LINES;
  const text = capped ? all.slice(-MAX_RENDER_LINES).join("\n") : all.join("\n");

  return (
    <div className="logs">
      <div className="logs-bar">
        <select className="field log-pick mono" value={selected} disabled={files.length === 0}
          onChange={(e) => setSelected(e.target.value)} aria-label="Log">
          {files.map((f) => <option key={f} value={f}>{f}</option>)}
        </select>
        <select className="field" value={lines} onChange={(e) => setLines(Number(e.target.value))}
          aria-label="Lines to show" title="How many of the newest lines to show">
          {LINE_CHOICES.map((n) => <option key={n} value={n}>last {n} lines</option>)}
        </select>
        <span className="spacer" />
        {loading && <span className="spinner" aria-label="Loading" />}
        <button className="btn icon" title="Reload" aria-label="Reload" onClick={() => void refresh(selected, lines)}><Icon name="restart" /></button>
      </div>

      {listed && files.length === 0 ? (
        <div className="empty">
          <div style={{ fontWeight: 600, marginBottom: 6 }}>No logs yet</div>
          Start services and hit a site — nginx/PHP/site logs will appear here.
        </div>
      ) : (
        <>
          {capped && <div className="muted small">Showing the last {MAX_RENDER_LINES.toLocaleString()} lines.</div>}
          <div className="log-box" ref={boxRef}>
            <pre>{!listed || (loading && text === "") ? "Loading…" : text === "" ? "(empty)" : text}</pre>
          </div>
        </>
      )}
    </div>
  );
}
