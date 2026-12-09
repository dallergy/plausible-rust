import { useEffect, useMemo, useState } from 'preact/hooks';
import { segments as segmentsApi, share, sites as sitesApi, stats, type Comparison, type CompareMode, type Segment, type Metric, type Site, type StatsQuery } from '../lib/api';
import { navigate, Link, useLocation } from '../lib/router';
import { countryName, fmtDate, fmtDuration, fmtNum, fmtPct } from '../lib/format';
import { useInterval, useNarrow, useOutsideClose, useResource } from '../lib/hooks';
import { DIMENSIONS, INTERVALS, INTERVAL_LABEL, RANGES, dimLabel, filtersParam, parseFilters, nowIn, type Filter, type RangeKey } from '../lib/query';
import { Chart, type Point } from '../components/Chart';
import { Dialog, ErrorNote, Field, Icon, Skeleton, Switch, TopBar, toast } from '../components/ui';
import { Conversions } from './Conversions';

interface MetricDef { key: Metric; label: string; fmt: (v: number) => string; lowerIsBetter?: boolean }
export const METRICS: MetricDef[] = [
  { key: 'visitors', label: 'Unique visitors', fmt: fmtNum },
  { key: 'visits', label: 'Total visits', fmt: fmtNum },
  { key: 'pageviews', label: 'Pageviews', fmt: fmtNum },
  { key: 'views_per_visit', label: 'Views per visit', fmt: (v) => v.toFixed(2) },
  { key: 'bounce_rate', label: 'Bounce rate', fmt: (v) => fmtPct(v), lowerIsBetter: true },
  { key: 'visit_duration', label: 'Visit duration', fmt: fmtDuration },
];

export interface DashCtx { domain: string; q: StatsQuery; range: RangeKey; filters: Filter[]; canEdit: boolean; segments: Segment[]; refreshSegments: () => void; addFilter: (f: Filter, label?: string) => void; total: number; shared: boolean }

export function Dashboard({ domain, initials, shared }: { domain: string; initials?: string; shared?: boolean }) {
  const { search } = useLocation();
  const authToken = search.get('auth') || undefined;
  const site = useResource<Site & { password_required?: boolean; slug?: string }>(() => shared
    ? share.get(domain, authToken || '').then((s) => ({ domain: s.domain, timezone: s.timezone, public: s.public, role: 'viewer', password_required: s.password_required, slug: s.shared_link?.slug || authToken } as Site & { password_required?: boolean; slug?: string }))
    : sitesApi.get(domain), [domain]);
  const tz = site.data?.timezone || 'UTC';
  const range = (search.get('period') as RangeKey) || '30d';
  const custom = search.get('date')?.split(',') as [string, string] | undefined;
  const filters = parseFilters(search.get('f'));
  // Comparison lives in the URL like CE: compare=off|previous_period|year_over_year|custom, compare_from/compare_to, match_dow=off.
  const cmpParam = search.get('compare');
  const cmpMode: CompareMode = cmpParam === 'year_over_year' || cmpParam === 'custom' ? cmpParam : 'previous_period';
  const cmpFrom = search.get('compare_from') || undefined, cmpTo = search.get('compare_to') || undefined;
  const compare = cmpParam !== 'off' && range !== 'realtime' && range !== 'all' && (cmpMode !== 'custom' || !!(cmpFrom && cmpTo));
  const cmp: Comparison | null = compare ? { mode: cmpMode, from: cmpFrom, to: cmpTo, matchDow: search.get('match_dow') !== 'off' } : null;
  const cmpLabel = cmpMode === 'year_over_year' ? 'Last year' : cmpMode === 'custom' ? 'Comparison' : 'Previous period';
  const withImported = search.get('imported') !== 'off';
  const ivs = INTERVALS[range] || ['date'];
  const interval = ivs.includes(search.get('interval') || '') ? search.get('interval')! : ivs[0];
  const [metric, setMetric] = useState<Metric>('visitors');

  const setParam = (patch: Record<string, string | null>) => {
    const p = new URLSearchParams(location.search);
    Object.entries(patch).forEach(([k, v]) => (v == null ? p.delete(k) : p.set(k, v)));
    const s = p.toString(); navigate(location.pathname + (s ? '?' + s : ''), true);
  };
  // City and region rows carry ids; filter by name instead (the server accepts visit:city_name / visit:region_name) so chips read well.
  const addFilter = (f: Filter, label?: string) => {
    if (label && (f.key === 'visit:city' || f.key === 'visit:region')) f = { ...f, key: f.key + '_name', value: label };
    const base = f.key.replace(/_name$/, '');
    setParam({ f: filtersParam(filters.filter((x) => x.key.replace(/_name$/, '') !== base).concat([f])) });
  };
  const removeFilter = (i: number) => { const fs = filters.filter((_, j) => j !== i); setParam({ f: fs.length ? filtersParam(fs) : null }); };

  const q: StatsQuery = {
    site_id: domain, auth: authToken, filters: filters.length ? filtersParam(filters) : undefined, with_imported: withImported || undefined,
    ...(range === 'custom' ? { period: 'custom', date: custom?.join(',') } : { period: range }),
  };
  const qKey = JSON.stringify(q);

  const cmpKey = JSON.stringify(cmp);
  const aggRes = useResource(() => stats.aggregate(q, METRICS.map((m) => m.key), cmp), [qKey, cmpKey]);
  const agg = { ...aggRes, data: aggRes.data?.results };
  // The server says which window it compared against; the dashed line uses the same one.
  const cmpWin = compare ? aggRes.data?.comparison : null;
  const curSeries = useResource(() => stats.timeseries(q, metric, interval), [qKey, metric, interval]);
  const prevSeries = useResource(() => cmpWin ? stats.timeseries({ ...q, period: 'custom', date: `${cmpWin.from},${cmpWin.to}` }, metric, interval).catch(() => []) : Promise.resolve([]),
    [qKey, metric, interval, cmpWin?.from, cmpWin?.to]);
  const series = useMemo((): { data?: Point[]; error?: Error | null } => {
    const cur = curSeries.data; if (!cur) return { error: curSeries.error };
    const prev = compare ? prevSeries.data || [] : [];
    const style = interval === 'month' ? 'month' : interval === 'hour' ? (range === 'day' ? 'minute' : 'hour') : interval === 'minute' ? 'minute' : 'day';
    const now = nowIn(tz);
    return { data: cur.map((r, i) => ({
      label: (interval === 'week' ? 'Week of ' : '') + fmtDate(String(r.date), style as 'day'),
      // Buckets that start in the future have no data yet: leave a gap instead of a drop to zero.
      value: r[metric] == null || String(r.date) > now ? null : Number(r[metric]),
      prev: prev[i] && prev[i][metric] != null ? Number(prev[i][metric]) : null,
      prevLabel: prev[i] ? (interval === 'week' ? 'Week of ' : '') + fmtDate(String(prev[i].date), style as 'day') : '',
    })) };
  }, [curSeries.data, curSeries.error, prevSeries.data, compare]);
  const [cmpCustomOpen, setCmpCustomOpen] = useState(false);
  const cmpCtl: CompareCtl = { enabled: compare, mode: cmpMode, matchDow: search.get('match_dow') !== 'off', label: cmpLabel, can: range !== 'realtime' && range !== 'all',
    set: (m) => m === 'custom' ? setCmpCustomOpen(true) : setParam({ compare: m === 'previous_period' ? null : m, compare_from: null, compare_to: null }),
    toggleDow: () => setParam({ match_dow: search.get('match_dow') === 'off' ? null : 'off' }) };

  const [live, setLive] = useState<number | null>(null);
  const pollLive = () => stats.realtime(domain, authToken).then(setLive).catch(() => {});
  useEffect(() => { pollLive(); }, [domain]);
  useInterval(pollLive, 30000);
  useEffect(() => { document.title = `${domain} · Analytics`; }, [domain]);

  const m = METRICS.find((x) => x.key === metric)!;
  const total = Number(agg.data?.visitors?.value ?? 0);
  const segs = useResource(() => shared ? Promise.resolve([] as Segment[]) : segmentsApi.list(domain).catch(() => [] as Segment[]), [domain]);
  const ctx: DashCtx = { domain, q, range, filters, canEdit: !!site.data && site.data.role !== 'viewer' && site.data.role !== 'billing', segments: segs.data || [], refreshSegments: segs.refresh, addFilter, total, shared: !!shared };
  // Like CE: with one source filtered, Sources drills into its referrers, and Google into search terms.
  const srcFilter = filters.find((f) => f.key === 'visit:source' && f.op === '==' && !f.value.includes('|'));
  const sourceTabs: [string, string, string][] = srcFilter
    ? [...(srcFilter.value === 'Google' ? [['gsc', 'Search terms', 'Search term'] as [string, string, string]] : []), ['visit:referrer', 'Referrers', 'Referrer'], ['utm', 'Campaigns', 'Campaign']]
    : [['visit:channel', 'Channels', 'Channel'], ['visit:source', 'Sources', 'Source'], ['utm', 'Campaigns', 'Campaign']];
  const segName = (id: string) => (segs.data || []).find((x) => String(x.id) === id)?.name || `#${id}`;
  const rangeTitle = range === 'custom' && custom ? `${fmtDate(custom[0], 'long')} – ${fmtDate(custom[1], 'long')}` : RANGES.find((r) => r.key === range)?.title;
  const [customOpen, setCustomOpen] = useState(false);
  const narrow = useNarrow();
  if (shared && site.data?.password_required) return <Unlock domain={domain} slug={site.data.slug || ''} onDone={site.refresh} />;

  return <>
    <TopBar initials={shared ? undefined : initials}>
      {shared ? <span style={{ fontWeight: 600 }}>{domain}</span> : <SiteSwitcher domain={domain} />}
      <button class="btn btn-ghost live-btn" onClick={() => setParam({ period: 'realtime', date: null, interval: null })} title="Show realtime" aria-label={`${live ?? 0} current visitors, show realtime`}>
        <span class="live-dot" /><span class="num"><strong style={{ color: 'var(--ink)', fontWeight: 600 }}>{live ?? '–'}</strong><span class="lbl"> current visitors</span></span>
      </button>
      {!shared && site.data && site.data.role !== 'viewer' && <Link class="btn btn-ghost icon-sm" href={`/${encodeURIComponent(domain)}/settings/general`} aria-label="Site settings"><Icon name="gear" /><span class="lbl">Settings</span></Link>}
    </TopBar>
    <main class="page">
      <ErrorNote error={site.error} />
      <div class="row-flex dash-controls" style={{ position: 'relative' }}>
        <FilterMenu ctx={ctx} />
        {filters.map((f, i) => <span class="chip" key={i}>{f.key === 'segment' ? <>Segment <strong style={{ fontWeight: 600 }}>{f.value.split('|').map(segName).join(', ')}</strong></> : <>{dimLabel(f.key)} {f.op === '==' ? 'is' : 'is not'} {f.key === 'visit:country' ? countryName(f.value) : f.value}</>}
          <button aria-label={`Remove filter ${dimLabel(f.key)}`} onClick={() => removeFilter(i)}><Icon name="x" size={12} stroke={2.4} /></button></span>)}
        {filters.length > 1 && <button class="link-btn" style={{ color: 'var(--muted)' }} onClick={() => setParam({ f: null })}>Clear all</button>}
        <div class="spacer" />
        {cmpCtl.can && <CompareMenu c={cmpCtl} />}
        {site.data?.has_imported_data && <label class="btn hide-sm" style={{ cursor: 'pointer', color: 'var(--ink2)', fontWeight: 400 }} title="Include data imported from Google Analytics or CSV">
          <input type="checkbox" checked={withImported} onChange={() => setParam({ imported: withImported ? 'off' : null })} style={{ accentColor: 'var(--accent)', margin: 0 }} />Imported data</label>}
        <DateMenu range={range} title={rangeTitle || ''} cmp={cmpCtl}
          onRange={(k) => setParam({ period: k, date: null, interval: null })} onCustom={() => setCustomOpen(true)}
          imported={site.data?.has_imported_data ? withImported : undefined} onImported={() => setParam({ imported: withImported ? 'off' : null })} />
        <div class="seg hide-sm" role="group" aria-label="Date range">
          {RANGES.map((r) => <button key={r.key} aria-pressed={range === r.key} onClick={() => setParam({ period: r.key, date: null, interval: null })}>{r.label}</button>)}
          <button aria-pressed={range === 'custom'} aria-label="Custom range" onClick={() => setCustomOpen(true)}><Icon name="calendar" size={15} /></button>
        </div>
      </div>
      {cmpCustomOpen && <CustomRange title="Compare with" initial={cmpFrom && cmpTo ? [cmpFrom, cmpTo] : undefined} onClose={() => setCmpCustomOpen(false)} onApply={(a, b) => { setCmpCustomOpen(false); setParam({ compare: 'custom', compare_from: a, compare_to: b }); }} />}
      {customOpen && <CustomRange initial={custom} onClose={() => setCustomOpen(false)} onApply={(a, b) => { setCustomOpen(false); setParam({ period: 'custom', date: `${a},${b}`, interval: null }); }} />}

      <section class="card" aria-label="Overview" style={{ overflow: 'hidden' }}>
        <div class="kpi-grid">
          {METRICS.map((d) => {
            const v = agg.data?.[d.key]; const ch = v?.change; const good = ch != null && (d.lowerIsBetter ? ch < 0 : ch > 0);
            return <button key={d.key} aria-pressed={metric === d.key} onClick={() => setMetric(d.key)} class="kpi"
              >
              <span class="kpi-label">{d.label}</span>
              {agg.loading && !agg.data ? <span class="skeleton" style={{ height: 30, width: 90 }} /> :
                <span class="num display kpi-val">{v ? d.fmt(Number(v.value)) : '—'}</span>}
              {compare && <span class="num kpi-ch" style={{ color: ch == null ? 'var(--muted)' : ch === 0 ? 'var(--muted)' : good ? 'var(--good)' : 'var(--bad)' }}>
                {ch == null ? 'No previous data' : <>{`${ch > 0 ? '↑' : ch < 0 ? '↓' : ''} ${Math.abs(ch).toFixed(d.key === 'bounce_rate' ? 0 : 1)}${d.key === 'bounce_rate' ? ' pts' : '%'}`} <span class="lbl" style={{ color: 'var(--muted)', fontWeight: 400 }}>vs prev.</span></>}</span>}
              <span class="kpi-bar" style={{ background: metric === d.key ? 'var(--accent)' : 'transparent' }} />
            </button>;
          })}
        </div>
        <div class="chart-box">
          <div class="row-flex" style={{ gap: 12, marginBottom: 14 }}>
            <strong style={{ fontWeight: 600 }}>{m.label}</strong><span class="muted">{rangeTitle}</span>
            <div class="spacer" />
            <span class="hide-sm" style={{ display: 'flex', alignItems: 'center', gap: 14, fontSize: 12.5, color: 'var(--ink2)' }}>
              <span style={{ display: 'flex', alignItems: 'center', gap: 6 }}><span style={{ width: 14, height: 2, borderRadius: 2, background: 'var(--accent)' }} />This period</span>
              {compare && <span style={{ display: 'flex', alignItems: 'center', gap: 6 }}><span style={{ width: 14, borderTop: '2px dashed var(--cmp)' }} />{cmpLabel}</span>}
            </span>
            <a class="btn btn-ghost btn-icon hide-sm" href={`/${encodeURIComponent(domain)}/export${qsOf({ period: q.period, date: q.date, filters: q.filters, with_imported: q.with_imported ? 'true' : undefined, auth: q.auth })}`} download aria-label="Download CSV export" title="Download CSV export"><Icon name="download" size={15} /></a>
            {ivs.length > 1 && <div class="tabs" role="group" aria-label="Interval">{ivs.map((iv) => <button key={iv} aria-pressed={iv === interval} onClick={() => setParam({ interval: iv })}>{INTERVAL_LABEL[iv]}</button>)}</div>}
          </div>
          <ErrorNote error={series.error || agg.error} />
          {series.data ? <Chart points={series.data} fmt={m.fmt} label={`${m.label}, ${rangeTitle}`} compare={compare} lowerIsBetter={m.lowerIsBetter} height={narrow ? 190 : 260} /> : <div class="skeleton" style={{ height: narrow ? 190 : 260 }} />}
        </div>
      </section>

      <div class="grid-panels">
        <Panel ctx={ctx} title="Sources" tabs={sourceTabs} />
        <Panel ctx={ctx} title="Pages" tabs={[['event:page', 'Top pages', 'Page'], ['visit:entry_page', 'Entry pages', 'Entry page'], ['visit:exit_page', 'Exit pages', 'Exit page']]} />
        <Panel ctx={ctx} title="Locations" tabs={[['visit:country', 'Countries', 'Country'], ['visit:region', 'Regions', 'Region'], ['visit:city', 'Cities', 'City']]} />
        <Panel ctx={ctx} title="Devices" tabs={[['visit:browser', 'Browsers', 'Browser'], ['visit:os', 'Operating systems', 'OS'], ['visit:device', 'Screen sizes', 'Screen size']]} />
      </div>
      <Conversions ctx={ctx} />
      <footer class="row-flex muted" style={{ justifyContent: 'space-between', fontSize: 12.5, padding: '8px 4px 24px' }}>
        <span>Times in {tz}.</span><span>Self-hosted · Rust + Postgres</span>
      </footer>
    </main>
  </>;
}

function SiteSwitcher({ domain }: { domain: string }) {
  const [open, setOpen] = useState(false);
  const ref = useOutsideClose(open, () => setOpen(false));
  const list = useResource(() => open ? sitesApi.list() : Promise.resolve(undefined), [open]);
  return <div ref={ref} style={{ position: 'relative' }}>
    <button class="btn" aria-expanded={open} aria-haspopup="menu" onClick={() => setOpen(!open)} style={{ fontWeight: 600 }}>
      <span aria-hidden="true" class="cc" style={{ background: 'var(--soft)', color: 'var(--accent-ink)', border: 0, width: 18 }}>{domain[0]?.toUpperCase()}</span>{domain}<Icon name="chevron" size={14} stroke={2} />
    </button>
    {open && <div class="pop" role="menu" style={{ top: 42, left: 0, width: 280 }}>
      {list.data ? list.data.map((s) => <Link key={s.domain} role="menuitem" class="menu-item" href={`/${encodeURIComponent(s.domain)}`} onClick={() => setOpen(false)} style={{ color: 'var(--ink)', textDecoration: 'none' }}>
        <span style={{ fontWeight: s.domain === domain ? 600 : 500 }}>{s.domain}</span><span class="muted num" style={{ fontSize: 12 }}>{fmtNum(s.visitors_24h ?? 0)}</span></Link>) : <Skeleton rows={3} h={30} />}
      <div style={{ borderTop: '1px solid var(--line2)', margin: '6px 0' }} />
      <Link role="menuitem" class="menu-item" href="/sites" style={{ color: 'var(--ink2)', textDecoration: 'none' }}>All sites</Link>
    </div>}
  </div>;
}

function CustomRange({ initial, onClose, onApply, title = 'Custom date range' }: { initial?: [string, string]; onClose: () => void; onApply: (a: string, b: string) => void; title?: string }) {
  const [a, setA] = useState(initial?.[0] || ''); const [b, setB] = useState(initial?.[1] || '');
  const ok = a && b && a <= b;
  return <Dialog title={title} onClose={onClose} footer={<><button class="btn" onClick={onClose}>Cancel</button><button class="btn btn-primary" disabled={!ok} onClick={() => onApply(a, b)}>Apply</button></>}>
    <div class="dialog-body"><div class="form-grid">
      <label class="field">From<input class="input" type="date" value={a} max={b || undefined} onInput={(e) => setA((e.target as HTMLInputElement).value)} /></label>
      <label class="field">To<input class="input" type="date" value={b} min={a || undefined} onInput={(e) => setB((e.target as HTMLInputElement).value)} /></label>
    </div></div>
  </Dialog>;
}

/* ---------- Filters ---------- */
function FilterMenu({ ctx }: { ctx: DashCtx }) {
  const [open, setOpen] = useState(false);
  const [dim, setDim] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const ref = useOutsideClose(open, () => setOpen(false));
  return <div ref={ref} style={{ position: 'relative' }}>
    <button class="btn" aria-expanded={open} aria-haspopup="menu" onClick={() => setOpen(!open)}><Icon name="filter" size={15} />Filter</button>
    {open && <div class="pop" role="menu" style={{ top: 42, left: 0, width: 320, maxHeight: 420, overflowY: 'auto' }}>
      {!ctx.shared && (ctx.segments.length > 0 || ctx.filters.some((f) => f.key !== 'segment')) && <>
        <div class="muted" style={{ padding: '8px 10px 6px', fontSize: 12, fontWeight: 500 }}>Segments</div>
        {ctx.segments.map((sg) => <div key={sg.id} class="menu-item" style={{ paddingRight: 4 }}>
          <button role="menuitem" class="link-btn" style={{ flex: 1, textAlign: 'left', color: 'var(--ink)', fontWeight: 500, padding: '8px 0' }} onClick={() => { ctx.addFilter({ key: 'segment', op: '==', value: String(sg.id) }); setOpen(false); }}>{sg.name}</button>
          <span class="muted" style={{ fontSize: 12 }}>{sg.type === 'site' ? 'Site' : 'Personal'}</span>
          {(sg.type === 'personal' || ctx.canEdit) && <button class="btn btn-ghost btn-icon btn-sm" aria-label={`Delete segment ${sg.name}`} onClick={() => segmentsApi.remove(ctx.domain, sg.id).then(ctx.refreshSegments).catch((e) => toast((e as Error).message))}><Icon name="x" size={13} /></button>}
        </div>)}
        {ctx.filters.some((f) => f.key !== 'segment') && <button role="menuitem" class="menu-item" onClick={() => { setSaving(true); setOpen(false); }}><span style={{ fontWeight: 500, color: 'var(--accent-ink)' }}>Save current filters as a segment…</span></button>}
        <div style={{ height: 1, background: 'var(--line)', margin: '4px 6px' }} />
      </>}
      <div class="muted" style={{ padding: '8px 10px 6px', fontSize: 12, fontWeight: 500 }}>Filter by</div>
      {DIMENSIONS.map((d) => <button key={d.key} role="menuitem" class="menu-item" onClick={() => { setDim(d.key); setOpen(false); }}><span style={{ fontWeight: 500 }}>{d.label}</span><span class="muted" style={{ fontSize: 12 }}>{d.hint}</span></button>)}
      <button role="menuitem" class="menu-item" onClick={() => { setDim('event:props:'); setOpen(false); }}><span style={{ fontWeight: 500 }}>Property</span><span class="muted" style={{ fontSize: 12 }}>Custom props</span></button>
    </div>}
    {dim != null && <FilterDialog ctx={ctx} dimension={dim} onClose={() => setDim(null)} />}
    {saving && <SaveSegment ctx={ctx} onClose={() => setSaving(false)} />}
  </div>;
}

function FilterDialog({ ctx, dimension, onClose }: { ctx: DashCtx; dimension: string; onClose: () => void }) {
  const [op, setOp] = useState<'==' | '!='>('==');
  const [value, setValue] = useState('');
  const [propKey, setPropKey] = useState('');
  const key = dimension === 'event:props:' ? 'event:props:' + propKey : dimension;
  const sq = { period: ctx.q.period, date: ctx.q.date, auth: ctx.q.auth, with_imported: ctx.q.with_imported ? 'true' : undefined };
  const props = useResource(() => dimension !== 'event:props:' ? Promise.resolve([] as string[]) :
    sitesApi.propKeysSeen(ctx.domain, sq).catch(() => [] as string[]).then((k) => k.length ? k : sitesApi.props(ctx.domain).catch(() => [] as string[])), [dimension]);
  const [term, setTerm] = useState('');
  useEffect(() => { const t = setTimeout(() => setTerm(value), 200); return () => clearTimeout(t); }, [value]);
  const name = key.startsWith('event:props:') ? 'custom-prop-values/' + key.slice('event:props:'.length) : key.split(':').pop()!;
  const sugg = useResource(async (): Promise<{ value: string; label: string }[]> => {
    if (key.endsWith(':')) return [];
    try { return await sitesApi.suggest(ctx.domain, name, { ...sq, q: term }); }
    catch { // older servers: fall back to a breakdown and filter locally
      const rows = await stats.breakdown({ ...ctx.q, filters: undefined }, key, ['visitors'], 50).catch(() => []);
      const f = key.startsWith('event:props:') ? name.split('/').pop()! : propName(key);
      return rows.map((r) => String(r[f] ?? '')).filter((v) => v && v.toLowerCase().includes(term.toLowerCase())).map((v) => ({ value: v, label: dimension === 'visit:country' ? countryName(v) : v }));
    }
  }, [key, term]);
  const options = (sugg.data || []).filter((o) => o.value !== '').slice(0, 8);
  const apply = (v: string, label?: string) => { if (!v || key.endsWith(':')) return; ctx.addFilter({ key, op, value: v }, label); onClose(); };
  return <Dialog title={`Filter by ${dimension === 'event:props:' ? 'property' : dimLabel(dimension)}`} onClose={onClose}
    footer={<><button class="btn" onClick={onClose}>Cancel</button><button class="btn btn-primary" disabled={!value || key.endsWith(':')} onClick={() => apply(value)}>Apply filter</button></>}>
    <div class="dialog-body">
      {dimension === 'event:props:' && <label class="field">Property<select class="select" value={propKey} onChange={(e) => setPropKey((e.target as HTMLSelectElement).value)}>
        <option value="">Choose a property</option>{(props.data || []).map((p) => <option key={p}>{p}</option>)}</select></label>}
      <div style={{ display: 'flex', gap: 8 }}>
        <select class="select" aria-label="Operator" style={{ width: 120 }} value={op} onChange={(e) => setOp((e.target as HTMLSelectElement).value as '==')}><option value="==">is</option><option value="!=">is not</option></select>
        <input class="input" autoFocus placeholder={dimension === 'visit:country' ? 'Country code, like DE' : 'Value'} value={value} onInput={(e) => setValue((e.target as HTMLInputElement).value)} onKeyDown={(e) => { if (e.key === 'Enter') apply(value); }} />
      </div>
      {options.length > 0 && <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
        {options.map((o) => <button key={o.value} class="menu-item" onClick={() => apply(o.value, o.label)}><span>{o.label || o.value}</span><span class="muted" style={{ fontSize: 12 }}>{dimension === 'visit:country' ? o.value : ''}</span></button>)}
      </div>}
    </div>
  </Dialog>;
}

/* ---------- Report panels ---------- */
export const propName = (property: string) => property.split(':').pop()!.replace(/^device$/, 'device');
const UTM = [['visit:utm_campaign', 'Campaign'], ['visit:utm_medium', 'Medium'], ['visit:utm_source', 'Source'], ['visit:utm_content', 'Content'], ['visit:utm_term', 'Term']];

export function rowName(property: string, r: Record<string, unknown>) {
  const p = propName(property);
  if (property === 'visit:city' || property === 'visit:region') return String(r[p + '_name'] ?? r.name ?? r[p] ?? '');
  if (property === 'visit:country') return countryName(String(r[p] ?? ''));
  return String(r[p] ?? '');
}

function Panel({ ctx, title, tabs }: { ctx: DashCtx; title: string; tabs: [string, string, string][] }) {
  const [tabState, setTab] = useState(tabs[0][0]);
  // Tabs change when a source filter is added; until the effect below runs, fall back to the first tab.
  const tab = tabs.some((t) => t[0] === tabState) ? tabState : tabs[0][0];
  const tabsKey = tabs.map((t) => t[0]).join();
  useEffect(() => { setTab(tabs[0][0]); }, [tabsKey]);
  const [utm, setUtm] = useState('visit:utm_campaign');
  const [detail, setDetail] = useState(false);
  const property = tab === 'utm' ? utm : tab;
  const col = tab === 'utm' ? UTM.find((u) => u[0] === utm)![1] : tabs.find((t) => t[0] === tab)![2];
  const isGsc = property === 'gsc';
  const data = useResource(() => isGsc
    ? stats.searchTerms(ctx.domain, ctx.q, 9).then((rs) => rs.map((t) => ({ gsc: t.name, visitors: t.visitors, impressions: t.impressions, ctr: t.ctr, position: t.position })))
    : stats.breakdown(ctx.q, property, ['visitors'], 9), [JSON.stringify(ctx.q), property]);
  const gscErr = isGsc && data.error ? gscMessage((data.error as { code?: string }).code, ctx.canEdit) : null;
  const rows = data.data || [];
  const max = Math.max(1, ...rows.map((r) => Number(r.visitors) || 0));
  const isCountry = property === 'visit:country';
  return <section class="card" style={{ padding: '16px 16px 12px', display: 'flex', flexDirection: 'column', minWidth: 0 }}>
    <div class="row-flex" style={{ marginBottom: 12 }}>
      <h2 class="display" style={{ margin: '0 8px 0 4px', fontSize: 15, fontWeight: 600, letterSpacing: '-0.01em' }}>{title}</h2>
      {tab === 'utm' && <select class="select" aria-label="UTM parameter" value={utm} onChange={(e) => setUtm((e.target as HTMLSelectElement).value)} style={{ height: 28, width: 'auto', padding: '0 8px', fontSize: 12.5 }}>{UTM.map((u) => <option key={u[0]} value={u[0]}>{u[1]}</option>)}</select>}
      <div class="spacer" />
      <div class="tabs" role="tablist" aria-label={title}>{tabs.map((t) => <button key={t[0]} role="tab" aria-selected={tab === t[0]} onClick={() => setTab(t[0])}>{t[1]}</button>)}</div>
    </div>
    <div class="col-head"><span style={{ flex: 1 }}>{col}</span><span style={{ width: 76, textAlign: 'right' }}>Visitors</span><span style={{ width: 56, textAlign: 'right' }}>%</span></div>
    {gscErr ? <div class="empty">{gscErr.text}{gscErr.link && <> <Link href={`/${encodeURIComponent(ctx.domain)}/settings/integrations`}>{gscErr.link}</Link></>}</div> : <ErrorNote error={data.error} />}
    {gscErr ? null : data.loading && !data.data ? (data.error ? null : <Skeleton rows={6} />) : rows.length === 0 ? <div class="empty">No data yet</div> :
      <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
        {rows.map((r, i) => {
          const raw = String(r[propName(property)] ?? ''); const v = Number(r.visitors) || 0;
          return <button key={i} class="bar-row" title={isGsc ? `${fmtNum(Number(r.impressions) || 0)} impressions · CTR ${fmtPct(Number(r.ctr) || 0)} · position ${(Number(r.position) || 0).toFixed(1)}` : `Filter by ${rowName(property, r)}`} onClick={() => { if (!isGsc) ctx.addFilter({ key: property, op: '==', value: raw }, rowName(property, r)); }}>
            <span class="fill" style={{ width: (v / max) * 100 + '%' }} />
            {isCountry && <span class="cc">{raw}</span>}
            <span class="name">{rowName(property, r) || '(none)'}</span>
            <span class="val num">{fmtNum(v)}</span>
            <span class="pct num">{ctx.total ? ((v / ctx.total) * 100).toFixed(1) + '%' : ''}</span>
          </button>;
        })}
      </div>}
    <div style={{ marginTop: 'auto', paddingTop: 10, display: 'flex', justifyContent: 'center' }}>
      <button class="btn btn-ghost btn-sm" onClick={() => setDetail(true)} disabled={!rows.length || isGsc}>View all<Icon name="arrow" size={14} stroke={2} /></button>
    </div>
    {detail && <DetailDialog ctx={ctx} property={property} title={`${title} · ${col}`} col={col} onClose={() => setDetail(false)} />}
  </section>;
}

const DETAIL_COLS: Record<string, [Metric, string, (v: number) => string][]> = {
  page: [['visitors', 'Visitors', fmtNum], ['pageviews', 'Pageviews', fmtNum], ['bounce_rate', 'Bounce rate', (v) => fmtPct(v)], ['time_on_page', 'Time on page', fmtDuration], ['scroll_depth', 'Scroll depth', (v) => fmtPct(v)]],
  entry: [['visitors', 'Visitors', fmtNum], ['visits', 'Entrances', fmtNum], ['bounce_rate', 'Bounce rate', (v) => fmtPct(v)], ['visit_duration', 'Visit duration', fmtDuration]],
  exit: [['visitors', 'Unique exits', fmtNum], ['visits', 'Total exits', fmtNum], ['exit_rate', 'Exit rate', (v) => fmtPct(v)]],
  visit: [['visitors', 'Visitors', fmtNum], ['visits', 'Visits', fmtNum], ['bounce_rate', 'Bounce rate', (v) => fmtPct(v)], ['visit_duration', 'Visit duration', fmtDuration]],
};

function DetailDialog({ ctx, property, title, col, onClose }: { ctx: DashCtx; property: string; title: string; col: string; onClose: () => void }) {
  const cols = property === 'event:page' ? DETAIL_COLS.page : property === 'visit:entry_page' ? DETAIL_COLS.entry : property === 'visit:exit_page' ? DETAIL_COLS.exit : DETAIL_COLS.visit;
  const [page, setPage] = useState(1);
  const [rows, setRows] = useState<Record<string, string | number | null>[]>([]);
  const [q, setQ] = useState('');
  const [sort, setSort] = useState<[Metric, number]>(['visitors', -1]);
  const data = useResource(() => stats.breakdown(ctx.q, property, cols.map((c) => c[0]), 100, page)
    .catch(() => stats.breakdown(ctx.q, property, ['visitors'], 100, page)), [page]);
  useEffect(() => { if (data.data) setRows((r) => (page === 1 ? data.data! : r.concat(data.data!))); }, [data.data]);
  const shown = useMemo(() => rows.filter((r) => rowName(property, r).toLowerCase().includes(q.toLowerCase()))
    .sort((a, b) => ((Number(a[sort[0]]) || 0) - (Number(b[sort[0]]) || 0)) * sort[1]), [rows, q, sort]);
  const max = Math.max(1, ...shown.map((r) => Number(r.visitors) || 0));
  const csv = () => {
    const head = [col, ...cols.map((c) => c[1])].join(',');
    const body = shown.map((r) => [JSON.stringify(rowName(property, r)), ...cols.map((c) => r[c[0]] ?? '')].join(',')).join('\n');
    const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob([head + '\n' + body], { type: 'text/csv' }));
    a.download = `${ctx.domain}-${propName(property)}.csv`; a.click(); URL.revokeObjectURL(a.href);
  };
  return <Dialog wide title={title} onClose={onClose} head={<>
    <label class="btn" style={{ minWidth: 240, justifyContent: 'flex-start', color: 'var(--muted)', cursor: 'text' }}><Icon name="search" size={15} /><input aria-label="Search rows" placeholder={`Search ${col.toLowerCase()}`} value={q} onInput={(e) => setQ((e.target as HTMLInputElement).value)} style={{ flex: 1, border: 0, outline: 0, background: 'transparent', color: 'var(--ink)' }} /></label>
    <button class="btn" onClick={csv}><Icon name="download" size={15} />CSV</button></>}>
    <div style={{ overflowX: 'auto', maxHeight: '62vh', overflowY: 'auto' }}>
      <div style={{ minWidth: 760, padding: '8px 12px 14px' }}>
        <div class="col-head" style={{ position: 'sticky', top: 0, background: 'var(--card)', zIndex: 1, height: 40, alignItems: 'center', margin: 0 }}>
          <span style={{ flex: 1 }}>{col}</span>
          {cols.map((c) => <button key={c[0]} aria-sort={sort[0] === c[0] ? (sort[1] < 0 ? 'descending' : 'ascending') : 'none'} onClick={() => setSort(sort[0] === c[0] ? [c[0], -sort[1]] : [c[0], -1])}
            style={{ width: 120, border: 0, background: 'transparent', textAlign: 'right', font: 'inherit', letterSpacing: 'inherit', textTransform: 'inherit', padding: 0, color: sort[0] === c[0] ? 'var(--ink)' : 'var(--muted)' }}>{c[1]} {sort[0] === c[0] ? (sort[1] < 0 ? '↓' : '↑') : ''}</button>)}
        </div>
        {data.loading && !rows.length ? <Skeleton rows={8} /> : shown.length === 0 ? <div class="empty">{q ? 'No rows match that search.' : 'No data yet'}</div> :
          shown.map((r, i) => <button key={i} class="bar-row" style={{ height: 40 }} onClick={() => { ctx.addFilter({ key: property, op: '==', value: String(r[propName(property)] ?? '') }, rowName(property, r)); onClose(); }}>
            <span class="fill" style={{ width: ((Number(r.visitors) || 0) / max) * 40 + '%' }} />
            <span class="name">{rowName(property, r) || '(none)'}</span>
            {cols.map((c) => <span key={c[0]} class="num" style={{ width: 120, textAlign: 'right', color: 'var(--ink2)' }}>{r[c[0]] == null ? '—' : c[2](Number(r[c[0]]))}</span>)}
          </button>)}
        {data.data && data.data.length === 100 && <div style={{ display: 'flex', justifyContent: 'center', paddingTop: 10 }}><button class="btn" onClick={() => setPage(page + 1)}>Load more</button></div>}
      </div>
    </div>
  </Dialog>;
}

function Unlock({ domain, slug, onDone }: { domain: string; slug: string; onDone: () => void }) {
  const [pw, setPw] = useState(''); const [err, setErr] = useState<string | null>(null);
  return <div class="page" style={{ minHeight: '90vh', alignItems: 'center', justifyContent: 'center' }}>
    <form class="card card-pad" style={{ width: '100%', maxWidth: 400 }} onSubmit={(e) => { e.preventDefault(); share.unlock(slug, pw).then(onDone).catch((x) => setErr(x.message)); }}>
      <div class="logo" aria-hidden="true">p</div>
      <div><h1 class="display" style={{ fontSize: 22, fontWeight: 600, marginBottom: 4 }}>{domain}</h1><p class="muted" style={{ margin: 0 }}>This dashboard is password protected.</p></div>
      <label class="field">Password<input class="input" type="password" autoFocus required value={pw} onInput={(e) => setPw((e.target as HTMLInputElement).value)} />{err && <span class="error">{err}</span>}</label>
      <button class="btn btn-primary btn-lg">View dashboard</button>
    </form>
  </div>;
}

/** Phones get one "Today ▾" menu instead of the segmented range control, like Plausible's date picker. */
function DateMenu({ range, title, cmp, onRange, onCustom, imported, onImported }: { range: RangeKey; title: string; cmp: CompareCtl; onRange: (k: RangeKey) => void; onCustom: () => void; imported?: boolean; onImported: () => void }) {
  const [open, setOpen] = useState(false);
  const ref = useOutsideClose(open, () => setOpen(false));
  const pick = (fn: () => void) => () => { setOpen(false); fn(); };
  return <div ref={ref} class="show-sm" style={{ position: 'relative' }}>
    <button class="btn" aria-expanded={open} aria-haspopup="menu" onClick={() => setOpen(!open)} style={{ maxWidth: 190 }}>
      <Icon name="calendar" size={15} /><span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{title}</span><Icon name="chevron" size={14} />
    </button>
    {open && <div class="pop" role="menu" style={{ top: 42, right: 0, width: 220 }}>
      {RANGES.map((r) => <button key={r.key} role="menuitemradio" aria-checked={range === r.key} class="menu-item" onClick={pick(() => onRange(r.key))}><span style={{ fontWeight: range === r.key ? 600 : 500 }}>{r.title}</span>{range === r.key && <Icon name="check" size={14} />}</button>)}
      <button role="menuitemradio" aria-checked={range === 'custom'} class="menu-item" onClick={pick(onCustom)}><span style={{ fontWeight: 500 }}>Custom range…</span></button>
      {cmp.can && <><div style={{ height: 1, background: 'var(--line)', margin: '4px 6px' }} /><CompareItems c={cmp} pick={pick} /></>}
      {imported !== undefined && <button role="menuitemcheckbox" aria-checked={imported} class="menu-item" onClick={pick(onImported)}><span style={{ fontWeight: 500 }}>Include imported data</span>{imported && <Icon name="check" size={14} />}</button>}
    </div>}
  </div>;
}

function qsOf(p: Record<string, string | undefined>) { const u = new URLSearchParams(); Object.entries(p).forEach(([k, v]) => { if (v) u.set(k, v); }); const t = u.toString(); return t ? '?' + t : ''; }

/** CE stores segments with v2 filters: [operator, dimension, clauses]. */
function toV2(f: Filter): unknown[] { return [f.op === '==' ? 'is' : 'is_not', f.key, f.value.split('|')]; }

function SaveSegment({ ctx, onClose }: { ctx: DashCtx; onClose: () => void }) {
  const [name, setName] = useState('');
  const [type, setType] = useState<'personal' | 'site'>('personal');
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const fs = ctx.filters.filter((f) => f.key !== 'segment');
  const save = async () => {
    setBusy(true); setErr(null);
    try {
      const sg = await segmentsApi.create(ctx.domain, { name: name.trim(), type, segment_data: { filters: fs.map(toV2), labels: {} } });
      ctx.refreshSegments(); toast(`Segment "${sg.name}" saved`); onClose();
    } catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return <Dialog title="Save as segment" onClose={onClose}
    footer={<><button class="btn" onClick={onClose}>Cancel</button><button class="btn btn-primary" disabled={!name.trim() || busy} onClick={save}>{busy ? 'Saving…' : 'Save segment'}</button></>}>
    <div class="dialog-body">
      <p class="muted" style={{ margin: 0 }}>{fs.map((f) => `${dimLabel(f.key)} ${f.op === '==' ? 'is' : 'is not'} ${f.value}`).join(' and ')}</p>
      <Field label="Name" error={err}><input class="input" autoFocus value={name} onInput={(e) => setName((e.target as HTMLInputElement).value)} onKeyDown={(e) => { if (e.key === 'Enter' && name.trim()) save(); }} placeholder="Paying customers" /></Field>
      <Field label="Who can use it" hint={ctx.canEdit ? 'Site segments are shared with everyone who can see this site.' : 'Only editors and owners can save site segments.'}>
        <select class="select" value={type} onChange={(e) => setType((e.target as HTMLSelectElement).value as 'site')}><option value="personal">Only me</option>{ctx.canEdit && <option value="site">Everyone on this site</option>}</select>
      </Field>
    </div>
  </Dialog>;
}

function gscMessage(code: string | undefined, canEdit: boolean): { text: string; link?: string } {
  if (code === 'not_configured') return canEdit ? { text: 'Search terms come from Google Search Console.', link: 'Connect it in site settings' } : { text: 'Search terms aren’t set up for this site.' };
  if (code === 'period_too_recent') return { text: 'Google sends search terms about 36 hours late. Pick a longer period.' };
  if (code === 'unsupported_filters') return { text: 'Search terms can’t be combined with the other filters you have on.' };
  return { text: 'Couldn’t load search terms from Google right now.' };
}

interface CompareCtl { enabled: boolean; mode: CompareMode; matchDow: boolean; label: string; can: boolean; set: (m: CompareMode | 'off') => void; toggleDow: () => void }

/** CE's "Compare to" choices plus the match-day-of-week toggle; shared by the desktop menu and the phone date menu. */
function CompareItems({ c, pick }: { c: CompareCtl; pick: (fn: () => void) => () => void }) {
  const opt = (m: CompareMode | 'off', label: string) => {
    const on = m === 'off' ? !c.enabled : c.enabled && c.mode === m;
    return <button key={m} role="menuitemradio" aria-checked={on} class="menu-item" onClick={pick(() => c.set(m))}><span style={{ fontWeight: on ? 600 : 500 }}>{label}</span>{on && <Icon name="check" size={14} />}</button>;
  };
  return <>
    <div class="muted" style={{ padding: '6px 10px 4px', fontSize: 12, fontWeight: 500 }}>Compare to</div>
    {opt('off', 'No comparison')}{opt('previous_period', 'Previous period')}{opt('year_over_year', 'Year over year')}{opt('custom', 'Custom period…')}
    {c.enabled && c.mode !== 'custom' && <button role="menuitemcheckbox" aria-checked={c.matchDow} class="menu-item" onClick={() => c.toggleDow()}>
      <span style={{ fontWeight: 500 }}>Match day of the week</span><Switch checked={c.matchDow} onChange={() => c.toggleDow()} label="Match day of the week" /></button>}
  </>;
}

function CompareMenu({ c }: { c: CompareCtl }) {
  const [open, setOpen] = useState(false);
  const ref = useOutsideClose(open, () => setOpen(false));
  const pick = (fn: () => void) => () => { setOpen(false); fn(); };
  return <div ref={ref} class="hide-sm" style={{ position: 'relative' }}>
    <button class="btn" aria-expanded={open} aria-haspopup="menu" onClick={() => setOpen(!open)} style={{ color: c.enabled ? 'var(--ink)' : 'var(--ink2)', fontWeight: c.enabled ? 500 : 400 }}>
      {c.enabled ? <><span style={{ width: 12, borderTop: '2px dashed var(--cmp)' }} />vs {c.label.toLowerCase()}</> : 'Compare'}<Icon name="chevron" size={14} /></button>
    {open && <div class="pop" role="menu" style={{ top: 42, right: 0, width: 250 }}><CompareItems c={c} pick={pick} /></div>}
  </div>;
}
