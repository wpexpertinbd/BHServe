// Searchable, paginated list of WebsiteRows — the shared core of SitesView, WebsitesPanel and
// ManagedAppsSection (SitesView.swift / WebsitesPanel.swift). Dashboard / Node / Python can reuse it.
import { useEffect, useMemo, useState, type ReactNode } from "react";
import type { Site } from "../../types";
import { WebsiteRow } from "./WebsiteRow";
import { pageCount, pageSlice } from "./common";

/** "Show: 10/15/20/50/100/All" (PerPagePicker) — the settings default is always an option. */
export function PerPagePicker({ size, setSize, settingsDefault }: { size: number; setSize(n: number): void; settingsDefault: number }) {
  const opts = [...new Set([10, 15, 20, 50, 100, settingsDefault])].filter((n) => n > 0).sort((a, b) => a - b);
  return (
    <label className="sx-show small muted" title="How many to show per page">
      Show
      <select className="sx-input sx-select-sm" value={size} onChange={(e) => setSize(Number(e.target.value))}>
        {opts.map((n) => <option key={n} value={n}>{n}</option>)}
        <option value={0}>All</option>
      </select>
    </label>
  );
}

/** Prev / "Page X of Y" / Next + jump-to-page (PageBar) — renders only when paginated. */
export function PageBar({ page, setPage, count }: { page: number; setPage(n: number): void; count: number }) {
  const [jump, setJump] = useState("");
  if (count <= 1) return null;
  const go = () => {
    const n = parseInt(jump.trim(), 10);
    if (Number.isInteger(n) && n >= 1) setPage(Math.min(n, count) - 1); // 1-based input → 0-based
    setJump("");
  };
  return (
    <div className="pagebar">
      <button className="btn icon" aria-label="Previous page" disabled={page <= 0} onClick={() => setPage(page - 1)}>‹</button>
      <span className="muted small">Page {Math.min(page, count - 1) + 1} of {count}</span>
      <button className="btn icon" aria-label="Next page" disabled={page >= count - 1} onClick={() => setPage(page + 1)}>›</button>
      <form className="pagebar-jump" onSubmit={(e) => { e.preventDefault(); go(); }}>
        <span className="muted small">Go to</span>
        <input className="sx-input sx-jump" inputMode="numeric" placeholder="#" aria-label="Page number" value={jump} onChange={(e) => setJump(e.target.value)} />
        <button type="submit" className="btn small" disabled={!/^\d+$/.test(jump.trim())}>Go</button>
      </form>
    </div>
  );
}

export function WebsitesList({ sites, defaultPerPage, header, emptyText }: {
  sites: Site[];
  defaultPerPage: number;
  /** Rendered at the left of the toolbar (title / count). */
  header?: ReactNode;
  emptyText: string;
}) {
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const [perPage, setPerPage] = useState(defaultPerPage);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? sites.filter((x) => x.name.toLowerCase().includes(q) || x.domain.toLowerCase().includes(q)) : sites;
  }, [sites, query]);
  const pages = pageCount(filtered.length, perPage);

  useEffect(() => { setPage(0); }, [query, perPage]);
  useEffect(() => { if (page > pages - 1) setPage(Math.max(0, pages - 1)); }, [page, pages]);

  return (
    <div className="sites-list">
      <div className="sites-toolbar">
        <div className="sites-toolbar-head">{header}</div>
        {sites.length > 0 && (
          <div className="sites-toolbar-tools">
            <PerPagePicker size={perPage} setSize={setPerPage} settingsDefault={defaultPerPage} />
            <input className="sx-input sx-search" type="search" placeholder="Search" aria-label="Search sites"
              value={query} onChange={(e) => setQuery(e.target.value)} />
          </div>
        )}
      </div>
      {sites.length === 0 ? (
        <div className="muted sx-pad">{emptyText}</div>
      ) : filtered.length === 0 ? (
        <div className="muted sx-pad">No sites match “{query}”.</div>
      ) : (
        <>
          <div className="card list">
            {pageSlice(filtered, page, perPage).map((site) => <WebsiteRow key={site.name} site={site} />)}
          </div>
          <PageBar page={page} setPage={setPage} count={pages} />
        </>
      )}
    </div>
  );
}
