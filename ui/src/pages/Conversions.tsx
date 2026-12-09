import { useEffect, useState } from 'preact/hooks';
import { getPref, setPref } from '../lib/prefs';
import { sites as sitesApi, stats } from '../lib/api';
import { fmtNum, fmtPct } from '../lib/format';
import { useResource } from '../lib/hooks';
import { Link } from '../lib/router';
import { ErrorNote, Skeleton } from '../components/ui';
import type { DashCtx } from './Dashboard';

type Tab = 'goals' | 'props' | 'funnels';

export function Conversions({ ctx }: { ctx: DashCtx }) {
  // Remembered per site like CE: behavioursTab__, prop_key__ (per goal when a goal filter is on), behavioursTabFunnel__.
  const [tab, setTabState] = useState<Tab>(() => { const t = getPref('behavioursTab', ctx.domain); return t === 'props' || t === 'funnels' ? t : 'goals'; });
  const setTab = (t: Tab) => { setTabState(t); setPref('behavioursTab', ctx.domain, t); };
  const goalF = ctx.filters.find((f) => f.key === 'event:goal' && f.op === '==')?.value;
  const propStore = goalF ? `${goalF}__prop_key` : 'prop_key';
  const [prop, setPropState] = useState(() => getPref(propStore, ctx.domain) || '');
  useEffect(() => { setPropState(getPref(propStore, ctx.domain) || getPref('prop_key', ctx.domain) || ''); }, [propStore]);
  const setProp = (k: string) => { setPropState(k); setPref(propStore, ctx.domain, k); };
  const [funnelId, setFunnelIdState] = useState<number | null>(null);
  const qk = JSON.stringify(ctx.q);
  const goals = useResource(() => tab === 'goals' ? stats.breakdown(ctx.q, 'event:goal', ['visitors', 'events', 'conversion_rate'], 20) : Promise.resolve(undefined), [qk, tab]);
  const propKeys = useResource(() => ctx.shared ? Promise.resolve([] as string[]) : sitesApi.props(ctx.domain).catch(() => [] as string[])
    // Like CE: with no allowlist, list the keys that appear in the data.
    .then((keys) => keys.length ? keys : sitesApi.propKeysSeen(ctx.domain, { period: ctx.q.period, date: ctx.q.date, auth: ctx.q.auth }).catch(() => [] as string[])), [ctx.domain, qk]);
  const key = (prop && (!propKeys.data || propKeys.data.includes(prop)) ? prop : '') || propKeys.data?.[0] || '';
  const props = useResource(() => tab === 'props' && key ? stats.breakdown(ctx.q, 'event:props:' + key, ['visitors', 'events', 'conversion_rate'], 20) : Promise.resolve(undefined), [qk, tab, key]);
  const funnels = useResource(() => ctx.shared ? Promise.resolve([]) : sitesApi.funnels(ctx.domain).catch(() => []), [ctx.domain]);
  const storedFunnel = getPref('behavioursTabFunnel', ctx.domain);
  const fid = funnelId ?? funnels.data?.find((f) => f.name === storedFunnel)?.id ?? funnels.data?.[0]?.id ?? null;
  const setFunnelId = (id: number | null) => { setFunnelIdState(id); const f = funnels.data?.find((x) => x.id === id); if (f) setPref('behavioursTabFunnel', ctx.domain, f.name); };
  const funnel = useResource(() => tab === 'funnels' && fid != null ? sitesApi.funnelResult(ctx.domain, fid, { period: ctx.q.period, ...(ctx.q.date ? { date: ctx.q.date } : {}), ...(ctx.q.filters ? { filters: ctx.q.filters } : {}) }) : Promise.resolve(undefined), [qk, tab, fid]);

  const listRes = tab === 'goals' ? goals : props;
  const rows = listRes.data || [];
  const nameKey = tab === 'goals' ? 'goal' : key;
  const max = Math.max(1, ...rows.map((r) => Number(r.visitors) || 0));
  const settings = `/${encodeURIComponent(ctx.domain)}/settings/`;

  return <section class="card conv" aria-label="Conversions" style={{ padding: 16 }}>
    <div class="row-flex" style={{ marginBottom: 12 }}>
      <h2 class="display" style={{ margin: '0 8px 0 4px', fontSize: 15, fontWeight: 600 }}>{tab === 'goals' ? 'Goal conversions' : tab === 'props' ? 'Custom properties' : 'Funnels'}</h2>
      {tab === 'props' && (propKeys.data?.length ?? 0) > 0 && <select class="select" aria-label="Property" value={key} onChange={(e) => setProp((e.target as HTMLSelectElement).value)} style={{ height: 28, width: 'auto', padding: '0 8px', fontSize: 12.5 }}>{propKeys.data!.map((k) => <option key={k}>{k}</option>)}</select>}
      {tab === 'funnels' && (funnels.data?.length ?? 0) > 0 && <select class="select" aria-label="Funnel" value={String(fid)} onChange={(e) => setFunnelId(Number((e.target as HTMLSelectElement).value))} style={{ height: 28, width: 'auto', padding: '0 8px', fontSize: 12.5 }}>{funnels.data!.map((f) => <option key={f.id} value={String(f.id)}>{f.name}</option>)}</select>}
      <div class="spacer" />
      <div class="tabs" role="tablist" aria-label="Conversions">
        {([['goals', 'Goals'], ['props', 'Properties'], ['funnels', 'Funnels']] as [Tab, string][]).map(([t, l]) => <button key={t} role="tab" aria-selected={tab === t} onClick={() => setTab(t)}>{l}</button>)}
      </div>
    </div>

    {tab !== 'funnels' && <>
      <ErrorNote error={listRes.error} />
      {tab === 'props' && propKeys.data && propKeys.data.length === 0 ? <Empty text="No custom properties yet." link={ctx.shared ? undefined : settings + 'properties'} linkText="Add a property" /> :
        listRes.loading && !listRes.data ? (listRes.error ? null : <Skeleton rows={4} />) : rows.length === 0 ? <Empty text={tab === 'goals' ? 'No goal conversions in this period.' : 'No values in this period.'} link={tab === 'goals' && !ctx.shared ? settings + 'goals' : undefined} linkText="Set up goals" /> :
        <div style={{ overflowX: 'auto' }}><div class="conv-table">
          <div class="col-head"><span style={{ flex: 1 }}>{tab === 'goals' ? 'Goal' : key}</span><span style={{ width: 96, textAlign: 'right' }}>Uniques</span><span style={{ width: 96, textAlign: 'right' }}>Total</span>{rows.some((r) => r.total_revenue != null) && <span style={{ width: 110, textAlign: 'right' }}>Revenue</span>}<span style={{ width: 72, textAlign: 'right' }}>CR</span></div>
          {rows.map((r, i) => <button key={i} class="bar-row" style={{ height: 40 }} onClick={() => ctx.addFilter({ key: tab === 'goals' ? 'event:goal' : 'event:props:' + key, op: '==', value: String(r[nameKey] ?? '') })}>
            <span class="fill" style={{ width: ((Number(r.visitors) || 0) / max) * 100 + '%' }} />
            <span class="name">{String(r[nameKey] ?? '(none)')}</span>
            <span class="num" style={{ width: 96, textAlign: 'right', fontWeight: 500 }}>{fmtNum(Number(r.visitors))}</span>
            <span class="num" style={{ width: 96, textAlign: 'right', color: 'var(--ink2)' }}>{fmtNum(Number(r.events))}</span>
            {rows.some((x) => x.total_revenue != null) && <span class="num" style={{ width: 110, textAlign: 'right', color: 'var(--ink2)' }}>{r.total_revenue == null ? '—' : String(r.total_revenue)}</span>}
            <span class="num" style={{ width: 72, textAlign: 'right', color: 'var(--muted)' }}>{fmtPct(Number(r.conversion_rate), 1)}</span>
          </button>)}
        </div></div>}
    </>}

    {tab === 'funnels' && <>
      <ErrorNote error={funnel.error} />
      {funnels.data && funnels.data.length === 0 ? <Empty text="No funnels yet. A funnel shows where visitors drop off between goals." link={ctx.shared ? undefined : settings + 'funnels'} linkText="Create a funnel" /> :
        !funnel.data ? (funnel.error ? null : <Skeleton h={180} />) :
        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(180px, 1fr))', gap: 12 }}>
          {funnel.data.steps.map((s, i) => {
            const first = funnel.data!.steps[0].visitors || 1;
            return <div key={i} style={{ display: 'flex', flexDirection: 'column', gap: 10, padding: 14, border: '1px solid var(--line2)', borderRadius: 12 }}>
              <div class="muted" style={{ fontSize: 12, fontWeight: 500 }}>Step {i + 1}</div>
              <div style={{ fontWeight: 600, minHeight: 40 }}>{s.name}</div>
              <div style={{ height: 120, display: 'flex', alignItems: 'flex-end', background: 'var(--line2)', borderRadius: 8, overflow: 'hidden' }}><div style={{ width: '100%', height: Math.max(2, (s.visitors / first) * 100) + '%', background: 'var(--accent)', borderRadius: '4px 4px 0 0' }} /></div>
              <div class="num" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'baseline' }}><span class="display" style={{ fontSize: 20, fontWeight: 600 }}>{fmtNum(s.visitors)}</span><span style={{ color: 'var(--ink2)', fontWeight: 500 }}>{fmtPct(s.conversion_rate, 1)}</span></div>
              <div class="num muted" style={{ fontSize: 12.5 }}>{i === 0 ? 'Entered funnel' : `Dropoff ${fmtPct(s.dropoff_percentage, 1)} (${fmtNum(s.dropoff)})`}</div>
            </div>;
          })}
        </div>}
    </>}
  </section>;
}

function Empty({ text, link, linkText }: { text: string; link?: string; linkText: string }) {
  return <div class="empty">{text}{link && <> <Link href={link}>{linkText}</Link></>}</div>;
}
