import { useEffect, useState } from 'preact/hooks';
import { isDark } from '../lib/theme';
import { countryName, fmtNum } from '../lib/format';

// Country outlines pre-projected at build time (Mercator, the same projection and frame as Plausible CE's
// map, from visionscarto-world-atlas 110m), so the dashboard needs no d3 at runtime. Loaded on first use.
type World = { w: number; h: number; c: [string, string][] };
let worldP: Promise<World> | null = null;
const loadWorld = () => (worldP ||= fetch('/world-110m.json').then((r) => r.json()));

function mix(a: string, b: string, t: number) {
  const pa = [1, 3, 5].map((i) => parseInt(a.slice(i, i + 2), 16)), pb = [1, 3, 5].map((i) => parseInt(b.slice(i, i + 2), 16));
  return '#' + pa.map((v, i) => Math.round(v + (pb[i] - v) * t).toString(16).padStart(2, '0')).join('');
}

export function WorldMap({ values, onPick, label = 'visitors' }: { values: Map<string, number>; onPick: (code: string) => void; label?: string }) {
  const [world, setWorld] = useState<World | null>(null);
  const [hover, setHover] = useState<{ code: string; x: number; y: number } | null>(null);
  useEffect(() => { loadWorld().then(setWorld).catch(() => {}); }, []);
  if (!world) return <div class="skeleton" style={{ aspectRatio: '475 / 335', width: '100%' }} />;
  const max = Math.max(1, ...values.values());
  const dark = isDark();
  const [lo, hi] = dark ? ['#2a276d', '#818cf8'] : ['#e0e7ff', '#4f46e5'];
  const empty = dark ? '#26262c' : '#ececf0';
  const hv = hover ? values.get(hover.code) ?? 0 : 0;
  return <div style={{ position: 'relative' }} onMouseLeave={() => setHover(null)}>
    <svg viewBox={`0 0 ${world.w} ${world.h}`} role="img" aria-label={`World map of ${label} by country`} style={{ width: '100%', height: 'auto', display: 'block' }}>
      {world.c.map(([code, d], i) => {
        const v = values.get(code) ?? 0;
        return <path key={i} d={d} fill={v ? mix(lo, hi, Math.sqrt(v / max)) : empty} stroke={hover?.code === code && code ? 'var(--ink)' : 'var(--card)'} stroke-width={hover?.code === code ? 1 : 0.5}
          style={{ cursor: v ? 'pointer' : 'default', transition: 'fill .15s' }}
          onMouseMove={(e) => { const r = (e.currentTarget.ownerSVGElement!.parentNode as HTMLElement).getBoundingClientRect(); setHover({ code, x: e.clientX - r.left, y: e.clientY - r.top }); }}
          onClick={() => { if (v && code) onPick(code); }} />;
      })}
    </svg>
    {hover && hover.code && <div class="pop" style={{ left: hover.x + 12, top: hover.y + 12, padding: '8px 10px', pointerEvents: 'none', whiteSpace: 'nowrap', fontSize: 13 }}>
      <div style={{ fontWeight: 600 }}>{countryName(hover.code)}</div>
      <div class="muted num"><strong style={{ color: 'var(--ink)', fontWeight: 600 }}>{fmtNum(hv)}</strong> {label}</div>
    </div>}
  </div>;
}
