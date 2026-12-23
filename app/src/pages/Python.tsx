// Port of PythonView.swift: managed Python interpreter + Python apps (`pysite add|start|stop|restart|rm|pip`).
import { useState } from "react";
import { useStore } from "../store";
import { Modal } from "../ui";
import { AppFields, FormState, ManagedApps } from "./settings/managed";
import { SYSTEM_SITES, cleanName, dirError, nameError, oneLine, validPort } from "./sites/common";
import { useSiteActions } from "./sites/actions";
import { useFormRun } from "../useFormRun";
import "./settings.css";
import { Icon } from "../icons";

export default function Python() {
  const s = useStore();
  const [adding, setAdding] = useState(false);
  const py = s.snap?.services.find((x) => x.key === "python");
  const installed = !!py?.installed;
  const tld = s.snap?.config.tld ?? "test";
  const apps = (s.snap?.sites ?? []).filter((x) => x.python && !SYSTEM_SITES.includes(x.name));

  return (
    <div className="stack">
      <div className="pg-toolbar">
        <button className="btn icon" aria-label="Refresh" title="Refresh" disabled={s.busy} onClick={() => s.reload()}><Icon name="restart" /></button>
      </div>

      <section>
        <h3 className="group-title">Interpreter</h3>
        {!installed ? (
          <div className="card pg-callout">
            <p className="muted">BHServe runs Python apps with a managed Python (Homebrew python@3.13). Install it once — each app then gets its own virtualenv for its dependencies.</p>
            <button className="btn" disabled={s.busy}
              onClick={() => s.runCapturing(["install", "python"], "installing python…", "Install python")}>Install Python</button>
          </div>
        ) : (
          <div className="pg-form">
            <div className="card row">
              <span className="pg-seal" aria-hidden>✔</span>
              <div className="row-main"><div className="mono">{py?.version || "Python installed"}</div></div>
              <button className="btn small" disabled={s.busy}
                onClick={() => s.runUser(["update", "python"], "updating python (brew upgrade)…")}>Update to latest</button>
            </div>
            <p className="muted small pg-note">
              Each Python app keeps its own dependencies in a <span className="mono">.venv</span> — use “pip install” on an app to install its requirements.txt.
            </p>
          </div>
        )}
      </section>

      <ManagedApps
        title="Python apps"
        apps={apps}
        emptyText={`No Python apps yet. Add one — Flask, Django, FastAPI, Gunicorn or Uvicorn. BHServe supervises the process and serves it at name.${tld} over HTTPS.`}
        addLabel="Add Python app"
        onAdd={() => setAdding(true)}
      />

      {adding && <AddPythonApp pyInstalled={installed} onClose={() => setAdding(false)} />}
    </div>
  );
}

/** AddPythonAppSheet. */
function AddPythonApp({ pyInstalled, onClose }: { pyInstalled: boolean; onClose(): void }) {
  const s = useStore();
  const act = useSiteActions();
  const form = useFormRun(onClose);
  const tld = s.snap?.config.tld ?? "test";
  const [name, setName] = useState("");
  const [dir, setDir] = useState("");
  const [port, setPort] = useState("8001");
  const [cmd, setCmd] = useState("python app.py");
  const [venv, setVenv] = useState(true);

  const n = cleanName(name);
  const problems: string[] = [];
  for (const e of [nameError(n, true), dirError(dir, s.info?.os)]) if (e) problems.push(e);
  if (port && !validPort(port)) problems.push("Port must be a number 1–65535.");
  if (!oneLine(cmd)) problems.push("The run command must be a single line.");
  const ready = !!n && dir.trim() !== "" && validPort(port) && problems.length === 0;

  const create = () => {
    if (ready) void form.run(async () => (await act.ensureSiteServices("python", "", "")) && act.addPySite(n, dir, port, cmd, venv));
  };

  return (
    <Modal title="Add Python app" onClose={onClose}>
      <div className="pg-form">
        <div className="pg-inline">
          <input className="pg-input pg-grow" placeholder="myapp" value={name} autoFocus spellCheck={false}
            onChange={(e) => setName(e.target.value)} />
          <span className="muted">.{tld}</span>
        </div>
        <p className="muted small pg-note">Flask / Django / FastAPI / Gunicorn / Uvicorn. The run command can use $PORT.</p>
        <AppFields title="App" startDir={s.snap?.config.sites_root} dir={dir} cmd={cmd} port={port} cmdHint="run command (e.g. uvicorn main:app --port $PORT)"
          onDir={setDir} onCmd={setCmd} onPort={setPort} />
        <label className="pg-check">
          <input type="checkbox" checked={venv} onChange={(e) => setVenv(e.target.checked)} />
          <span>Create a virtualenv (.venv) for this app</span>
        </label>
        {!pyInstalled && <div className="muted small">ⓘ Python isn’t installed yet — it’ll be installed when you create this app.</div>}
        {problems.map((p) => <div key={p} className="pg-warn small">{p}</div>)}
        <FormState form={form} />
      </div>
      <div className="modal-actions">
        <button className="btn" onClick={onClose}>{form.running ? "Close" : "Cancel"}</button>
        <button className="btn primary" disabled={!ready || s.busy || form.running} onClick={create}>Create</button>
      </div>
    </Modal>
  );
}
