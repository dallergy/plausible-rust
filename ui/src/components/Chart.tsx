import { useState } from 'preact/hooks';

export interface Point { label: string; value: number | null; prev?: number | null; prevLabel?: string }
const STEPS = [1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10];
function niceTop(v: number) { if (v <= 0) return 1; const p = Math.pow(10, Math.floor(Math.log10(v))); return (STEPS.find((s) => s * p >= v) ?? 10) * p; }

/** Line chart with an optional dashed previous-period line, a crosshair and a tooltip. */
export function Chart({ points, fmt, label, compare, height = 260, lowerIsBetter }: { points: Point[]; fmt: (v: number) => string; label: string; compare: boolean; height?: number; lowerIsBetter?: boolean }) {
  const [hover, setHover] = useState(-1);
  const n = points.length;
  const vals = points.map((p) => p.value ?? 0);
  const prevs = points.map((p) => p.prev ?? null);
  const hi = Math.max(4, ...vals, ...(compare ? prevs.filter((x): x is number => x != null) : []));
  const top = niceTop(hi);
  const H = 240;
  const X = (i: number) => (n <= 1 ? 500 : (i / (n - 1)) * 1000);
  const Y = (v: number) => H - (v / top) * (H - 8);
  const line = (arr: (number | null)[]) => {
    let d = '', pen = false;
    arr.forEach((v, i) => { if (v == null) { pen = false; return; } d += (pen ? 'L' : 'M') + X(i).toFixed(1) + ' ' + Y(v).toFixed(1) + ' '; pen = true; });
    return d.trim();
  };
  const lineD = line(points.map((p) => p.value));
  const firstI = points.findIndex((p) => p.value != null);
  let lastI = n - 1; while (lastI > 0 && points[lastI].value == null) lastI--;
  const areaD = lineD && !points.slice(firstI, lastI + 1).some((p) => p.value == null) ? `${lineD} L${X(lastI)} ${H} L${X(firstI)} ${H} Z` : '';
  const prevD = compare ? line(prevs) : '';
  const xn = Math.min(n, 6);
  const xTicks = Array.from({ length: xn }, (_, j) => points[Math.round((j * (n - 1)) / Math.max(1, xn - 1))]?.label ?? '');
  const h = hover >= 0 && hover < n ? hover : -1;
  const hp = h >= 0 ? X(h) / 10 : 0;
  const cur = h >= 0 ? points[h] : null;
  const delta = cur && cur.prev ? ((cur.value ?? 0) - cur.prev) / cur.prev * 100 : null;
  const good = delta != null && (lowerIsBetter ? delta < 0 : delta > 0);

  const onMove = (e: MouseEvent) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const i = Math.round(((e.clientX - r.left) / r.width) * (n - 1));
    setHover(Math.max(0, Math.min(n - 1, i)));
  };
  return <div style={{ display: 'flex', gap: 10 }}>
    <div class="num" aria-hidden="true" style={{ display: 'flex', flexDirection: 'column', justifyContent: 'space-between', height, paddingBottom: 22, fontSize: 11.5, color: 'var(--muted)', textAlign: 'right', minWidth: 40 }}>
      {[4, 3, 2, 1, 0].map((q) => <span key={q} style={{ lineHeight: 1 }}>{fmt((top * q) / 4)}</span>)}
    </div>
    <div style={{ flex: 1, minWidth: 0 }}>
      <div style={{ position: 'relative', height: height - 22 }} onMouseMove={onMove} onMouseLeave={() => setHover(-1)}>
        <svg viewBox={`0 0 1000 ${H}`} preserveAspectRatio="none" role="img" aria-label={label} style={{ position: 'absolute', inset: 0, width: '100%', height: '100%', overflow: 'visible' }}>
          <defs><linearGradient id="pl-fill" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="var(--accent)" stop-opacity="0.16" /><stop offset="1" stop-color="var(--accent)" stop-opacity="0" /></linearGradient></defs>
          {[0.5, 60, 120, 180].map((y) => <line key={y} x1="0" x2="1000" y1={y} y2={y} stroke="var(--grid)" vector-effect="non-scaling-stroke" />)}
          <line x1="0" x2="1000" y1={H - 0.5} y2={H - 0.5} stroke="var(--line)" vector-effect="non-scaling-stroke" />
          {areaD && <path d={areaD} fill="url(#pl-fill)" />}
          {prevD && <path d={prevD} fill="none" stroke="var(--cmp)" stroke-width="2" stroke-dasharray="5 5" stroke-linecap="round" vector-effect="non-scaling-stroke" />}
          {lineD && <path d={lineD} fill="none" stroke="var(--accent)" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" />}
          {h >= 0 && <line x1={X(h)} x2={X(h)} y1="0" y2={H} stroke="var(--ink2)" stroke-opacity="0.35" stroke-dasharray="3 3" vector-effect="non-scaling-stroke" />}
        </svg>
        {cur && <>
          <span style={{ position: 'absolute', left: hp + '%', top: (Y(cur.value ?? 0) / H) * 100 + '%', width: 10, height: 10, margin: '-5px 0 0 -5px', borderRadius: '50%', background: 'var(--accent)', boxShadow: '0 0 0 2px var(--card)', pointerEvents: 'none' }} />
          <div class="num" role="status" style={{ position: 'absolute', left: hp + '%', top: 8, transform: hp > 70 ? 'translateX(-100%)' : 'none', marginLeft: hp > 70 ? -14 : 14, zIndex: 5, minWidth: 190, background: 'var(--card)', border: '1px solid var(--line)', borderRadius: 10, boxShadow: 'var(--pop)', padding: '10px 12px', pointerEvents: 'none', fontSize: 12.5 }}>
            <div style={{ color: 'var(--muted)', marginBottom: 6 }}>{cur.label}</div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}><span style={{ width: 8, height: 8, borderRadius: 2, background: 'var(--accent)' }} /><span style={{ flex: 1, color: 'var(--ink2)' }}>{label}</span><strong style={{ fontWeight: 600 }}>{cur.value == null ? '—' : fmt(cur.value)}</strong></div>
            {compare && cur.prev != null && <>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 4 }}><span style={{ width: 8, height: 8, borderRadius: 2, background: 'var(--cmp)' }} /><span style={{ flex: 1, color: 'var(--ink2)' }}>{cur.prevLabel}</span><strong style={{ fontWeight: 600 }}>{fmt(cur.prev)}</strong></div>
              {delta != null && isFinite(delta) && <div style={{ marginTop: 6, color: good ? 'var(--good)' : 'var(--bad)', fontWeight: 500 }}>{delta >= 0 ? '↑' : '↓'} {Math.abs(delta).toFixed(1)}% vs previous</div>}
            </>}
          </div>
        </>}
      </div>
      <div class="num" aria-hidden="true" style={{ display: 'flex', justifyContent: 'space-between', marginTop: 8, fontSize: 11.5, color: 'var(--muted)' }}>{xTicks.map((t, i) => <span key={i}>{t}</span>)}</div>
    </div>
  </div>;
}

export function Sparkline({ values, height = 56, area = true }: { values: number[]; height?: number; area?: boolean }) {
  if (!values.length) return <div style={{ height }} />;
  const mx = Math.max(1, ...values) * 1.08, n = values.length;
  const d = values.map((v, i) => (i ? 'L' : 'M') + ((i / Math.max(1, n - 1)) * 240).toFixed(1) + ' ' + (56 - (v / mx) * 52).toFixed(1)).join(' ');
  return <svg viewBox="0 0 240 56" preserveAspectRatio="none" aria-hidden="true" style={{ width: '100%', height }}>
    {area && <path d={d + ' L240 56 L0 56 Z'} fill="var(--soft)" />}
    <path d={d} fill="none" stroke="var(--accent)" stroke-width="2" stroke-linejoin="round" vector-effect="non-scaling-stroke" />
  </svg>;
}
