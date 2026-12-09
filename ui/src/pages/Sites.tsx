import { useEffect, useState } from 'preact/hooks';
import { sites as api, type SiteSummary } from '../lib/api';
import { fmtNum } from '../lib/format';
import { useNarrow, useResource } from '../lib/hooks';
import { Link, navigate } from '../lib/router';
import { Dialog, ErrorNote, Field, Icon, TopBar, toast } from '../components/ui';
import { Sparkline } from '../components/Chart';
import { snippet, TIMEZONES } from './settings/shared';

export function Sites({ initials, adding }: { initials?: string; adding?: boolean }) {
  const list = useResource(api.list, []);
  const inv = useResource(() => api.invitations().catch(() => []), []);
  const [q, setQ] = useState('');
  const [view, setView] = useState<'grid' | 'list'>((localStorage.getItem('pl-sites-view') as 'grid') || 'grid');
  useEffect(() => { document.title = 'My sites · Oxide Analytics'; }, []);
  const shown = (list.data || []).filter((s) => s.domain.includes(q.trim().toLowerCase()))
    .sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned) || a.domain.localeCompare(b.domain));
  const narrow = useNarrow();
  const setV = (v: 'grid' | 'list') => { setView(v); localStorage.setItem('pl-sites-view', v); };

  return <>
    <TopBar initials={initials}><span style={{ fontWeight: 600 }}>Analytics</span></TopBar>
    <main class="page" style={{ paddingTop: 32, gap: 20 }}>
      <div class="row-flex sites-head" style={{ alignItems: 'flex-end', gap: 12 }}>
        <div class="sites-title"><h1 class="page-title">My sites</h1><div class="muted">Visitors in the last 24 hours</div></div>
        <label class="btn sites-search" style={{ minWidth: 240, justifyContent: 'flex-start', color: 'var(--muted)', cursor: 'text', fontWeight: 400 }}><Icon name="search" size={15} />
          <input aria-label="Search sites" placeholder="Search sites" value={q} onInput={(e) => setQ((e.target as HTMLInputElement).value)} style={{ flex: 1, border: 0, outline: 0, background: 'transparent', color: 'var(--ink)' }} /></label>
        <div class="seg hide-sm" role="group" aria-label="Layout"><button aria-pressed={view === 'grid'} onClick={() => setV('grid')}>Grid</button><button aria-pressed={view === 'list'} onClick={() => setV('list')}>List</button></div>
        <Link class="btn btn-primary sites-add" href="/sites/new" style={{ textDecoration: 'none' }}><Icon name="plus" size={15} stroke={2.2} />Add website</Link>
      </div>

      {(inv.data || []).map((i) => <div key={i.invitation_id} class="card notice" style={{ borderRadius: 14 }}>
        <span aria-hidden="true" class="cc" style={{ width: 32, height: 32, borderRadius: 8, background: 'var(--soft)', color: 'var(--accent-ink)', border: 0 }}><Icon name="mail" /></span>
        <div style={{ flex: 1, minWidth: 220 }}><strong style={{ fontWeight: 600 }}>{i.type === 'transfer' ? `${i.inviter || 'Someone'} wants to transfer ${i.site} to you` : `You were invited to ${i.type === 'team' ? (i.team?.name || 'a team') : i.site}`}</strong>{i.type !== 'transfer' && <span class="muted"> as {i.role}{i.inviter ? `, by ${i.inviter}` : ''}</span>}</div>
        <button class="btn btn-sm" onClick={() => api.rejectInvitation(i.invitation_id).then(inv.refresh)}>Decline</button>
        <button class="btn btn-sm btn-accent" onClick={() => api.acceptInvitation(i.invitation_id).then(() => { inv.refresh(); list.refresh(); toast('Invitation accepted'); }).catch((x) => toast(x.message))}>Accept</button>
      </div>)}

      <ErrorNote error={list.error} />
      {list.loading && !list.data ? <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(280px, 1fr))', gap: 16 }}>{[0, 1, 2].map((i) => <div key={i} class="skeleton" style={{ height: 170, borderRadius: 16 }} />)}</div> :
        list.data && list.data.length === 0 ? <div class="card empty" style={{ padding: 56 }}>
          <div class="display" style={{ fontSize: 20, fontWeight: 600, color: 'var(--ink)', marginBottom: 6 }}>Add your first website</div>
          <div style={{ marginBottom: 16 }}>It takes a minute: add the domain, paste one script tag, and visits start showing up.</div>
          <Link class="btn btn-primary" href="/sites/new" style={{ textDecoration: 'none' }}>Add website</Link></div> :
        shown.length === 0 ? <div class="empty">No sites match that search.</div> :
        (narrow || view === 'grid') ? <div class="sites-grid">{shown.map((s) => <SiteCard key={s.domain} s={s} onPin={list.refresh} />)}</div> :
        <div class="card" style={{ padding: 8, overflowX: 'auto' }}><div style={{ minWidth: 600 }}>{shown.map((s) => <SiteRow key={s.domain} s={s} />)}</div></div>}
    </main>
    {adding && <AddSite onClose={() => navigate('/sites')} onCreated={list.refresh} />}
  </>;
}

const delta = (c?: number | null) => c == null ? '' : `${c >= 0 ? '↑' : '↓'} ${Math.abs(c).toFixed(0)}%`;
const dcol = (c?: number | null) => c == null || c === 0 ? 'var(--muted)' : c > 0 ? 'var(--good)' : 'var(--bad)';
const initial = (d: string) => d.replace(/^www\./, '')[0]?.toUpperCase();

function SiteCard({ s, onPin }: { s: SiteSummary; onPin: () => void }) {
  return <div class="card site-card" style={{ position: 'relative', display: 'flex', flexDirection: 'column', gap: 14, padding: 18 }}>
    <div class="sc-head" style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
      <span aria-hidden="true" class="cc" style={{ width: 28, height: 28, borderRadius: 7, fontSize: 12 }}>{initial(s.domain)}</span>
      <div style={{ flex: 1, minWidth: 0 }}>
        <Link href={`/${encodeURIComponent(s.domain)}`} class="stretched" style={{ fontWeight: 600, color: 'var(--ink)', display: 'block', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{s.domain}</Link>
        <div class="muted" style={{ fontSize: 12, textTransform: 'capitalize' }}>{s.role}</div>
      </div>
      <button class="btn btn-ghost btn-sm" style={{ position: 'relative', zIndex: 2 }} aria-pressed={!!s.pinned} onClick={() => api.pin(s.domain, !s.pinned).then(onPin)}>{s.pinned ? 'Pinned' : 'Pin'}</button>
    </div>
    <div class="sc-spark"><Sparkline values={s.series || []} /></div>
    <div class="sc-num" style={{ display: 'flex', alignItems: 'baseline', gap: 8 }}>
      <span class="num display" style={{ fontSize: 24, fontWeight: 600 }}>{fmtNum(s.visitors_24h ?? 0)}</span><span class="muted">visitors</span>
      <div class="spacer" /><span class="num" style={{ fontWeight: 500, fontSize: 13, color: dcol(s.change) }}>{delta(s.change)}</span>
    </div>
  </div>;
}
function SiteRow({ s }: { s: SiteSummary }) {
  return <Link href={`/${encodeURIComponent(s.domain)}`} class="list-row" style={{ borderTop: 0, color: 'var(--ink)', textDecoration: 'none', gap: 14, minHeight: 56 }}>
    <span aria-hidden="true" class="cc" style={{ width: 28, height: 28, borderRadius: 7, fontSize: 12 }}>{initial(s.domain)}</span>
    <span style={{ flex: 1, fontWeight: 600 }}>{s.domain}</span>
    <span class="muted" style={{ width: 90, fontSize: 13, textTransform: 'capitalize' }}>{s.role}</span>
    <span style={{ width: 140 }}><Sparkline values={s.series || []} height={28} area={false} /></span>
    <span class="num" style={{ width: 80, textAlign: 'right', fontWeight: 600 }}>{fmtNum(s.visitors_24h ?? 0)}</span>
    <span class="num" style={{ width: 64, textAlign: 'right', fontSize: 13, color: dcol(s.change) }}>{delta(s.change)}</span>
  </Link>;
}

function AddSite({ onClose, onCreated }: { onClose: () => void; onCreated: () => void }) {
  const [step, setStep] = useState(1);
  const [domain, setDomain] = useState('');
  const [tz, setTz] = useState(Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC');
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [created, setCreated] = useState<{ script_url?: string } | null>(null);
  const clean = domain.trim().toLowerCase().replace(/^https?:\/\//, '').replace(/^www\./, '').replace(/\/.*$/, '');
  const create = async () => {
    setBusy(true); setErr(null);
    try { const s = await api.create({ domain: clean, timezone: tz }); let url: string | undefined = (s?.installation?.script_url as string | undefined) || undefined; if (!url) { try { url = ((await api.get(clean)).installation?.script_url as string | undefined) || undefined; } catch { /* fall back to the domain snippet */ } } setCreated({ script_url: url }); onCreated(); setStep(2); }
    catch (e) { setErr((e as Error).message); } finally { setBusy(false); }
  };
  return <Dialog title={step === 1 ? 'Add a website' : step === 2 ? 'Install the script' : 'Waiting for the first pageview'} onClose={onClose}
    footer={<>
      <button class="btn" onClick={() => (step === 1 ? onClose() : setStep(step - 1))}>{step === 1 ? 'Cancel' : 'Back'}</button>
      {step === 1 && <button class="btn btn-primary" disabled={!clean || busy} onClick={create}>{busy ? 'Adding…' : 'Continue'}</button>}
      {step === 2 && <button class="btn btn-primary" onClick={() => setStep(3)}>I added it</button>}
      {step === 3 && <Link class="btn btn-primary" href={`/${encodeURIComponent(clean)}`} style={{ textDecoration: 'none' }}>Go to dashboard</Link>}
    </>}>
    <div class="dialog-body">
      <div class="muted" style={{ fontSize: 12.5, fontWeight: 500, display: 'flex', gap: 8 }}>{['Site', 'Install', 'Verify'].map((l, i) => <span key={l} style={{ color: step === i + 1 ? 'var(--ink)' : undefined }}>{i + 1} {l}{i < 2 ? '  —' : ''}</span>)}</div>
      {step === 1 && <>
        <Field label="Domain" hint="No https:// or www. Subdomains are fine." error={err}><input class="input" autoFocus placeholder="example.com" value={domain} onInput={(e) => setDomain((e.target as HTMLInputElement).value)} onKeyDown={(e) => { if (e.key === 'Enter' && clean) create(); }} /></Field>
        <Field label="Reporting time zone"><select class="select" value={tz} onChange={(e) => setTz((e.target as HTMLSelectElement).value)}>{TIMEZONES().map((z) => <option key={z}>{z}</option>)}</select></Field>
      </>}
      {step === 2 && <>
        <p class="muted" style={{ margin: 0 }}>Paste this in the &lt;head&gt; of every page on {clean}. Extras like outbound links can be turned on later in site settings.</p>
        <div class="code">{snippet(clean, created || {})}</div>
        <div><button class="btn btn-sm" onClick={() => navigator.clipboard?.writeText(snippet(clean, created || {})).then(() => toast('Snippet copied'))}><Icon name="copy" size={14} />Copy snippet</button></div>
      </>}
      {step === 3 && <>
        <p class="muted" style={{ margin: 0 }}>Open {clean} in another tab. Your dashboard fills in as soon as a visit arrives.</p>
        <span style={{ display: 'flex', alignItems: 'center', gap: 8, fontWeight: 500, color: 'var(--ink2)' }}><span class="live-dot" />Listening for events…</span>
      </>}
    </div>
  </Dialog>;
}
