// Sites page — port of SitesView.swift (+ the row/sheets from WebsitesPanel.swift,
// SiteActionUI.swift and NodeSiteUI.swift, which live under ./sites/).
import { useState } from "react";
import { useStore } from "../store";
import { AddSiteSheet } from "./sites/Sheets";
import { WebsitesList } from "./sites/WebsitesList";
import { perPageDefault, realSites } from "./sites/common";
import "./sites.css";
import { Icon } from "../icons";

export { WebsiteRow } from "./sites/WebsiteRow";
export { WebsitesList, PageBar, PerPagePicker } from "./sites/WebsitesList";
export { AddSiteSheet } from "./sites/Sheets";

export default function Sites() {
  const s = useStore();
  const [adding, setAdding] = useState(false);
  const sites = realSites(s.snap); // your websites (managed tools live in the Web tools card)
  const tld = s.snap?.config.tld ?? "test";

  return (
    <div className="stack">
      {sites.length === 0 ? (
        <div className="card sites-empty">
          <div className="sites-empty-icon" aria-hidden><Icon name="globe" size={34} /></div>
          <h3>No sites yet</h3>
          <p className="muted">Add a site to serve it at name.{tld}.</p>
          <button className="btn primary" disabled={s.busy} onClick={() => setAdding(true)}>Add Site</button>
        </div>
      ) : (
        <WebsitesList
          sites={sites}
          defaultPerPage={perPageDefault("sidebarSitesPerPage", 15)}
          emptyText="No sites yet — add one."
          header={
            <>
              <span className="muted small">{sites.length} site{sites.length === 1 ? "" : "s"}</span>
              <button className="btn small primary" disabled={s.busy} onClick={() => setAdding(true)} title="Add site">＋ Add Site</button>
              <button className="btn icon" disabled={s.busy} onClick={() => s.reload()} title="Refresh" aria-label="Refresh"><Icon name="restart" /></button>
            </>
          }
        />
      )}
      {adding && <AddSiteSheet onClose={() => setAdding(false)} />}
    </div>
  );
}
