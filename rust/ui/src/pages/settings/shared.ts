// Script extensions, in the order CE builds the script file name.
export const EXTENSIONS: [string, string, string][] = [
  ['hash', 'Hash-based routing', 'For single-page apps that use #/ URLs'],
  ['outbound-links', 'Outbound links', 'Clicks to other sites'],
  ['file-downloads', 'File downloads', 'PDF, zip, dmg and other files'],
  ['404', '404 pages', 'Find broken links'],
  ['tagged-events', 'Tagged events', 'Clicks on elements with a CSS class'],
  ['revenue', 'Revenue', 'Attach amounts to custom events'],
  ['pageview-props', 'Pageview properties', 'Custom properties on every pageview'],
  ['manual', 'Manual pageviews', 'Send pageviews yourself, for custom routers'],
];
export function snippet(domain: string, ext: Record<string, boolean>) {
  const parts = ['script', ...EXTENSIONS.filter(([k]) => ext[k] && k !== '404').map(([k]) => k)];
  let s = `<script defer data-domain="${domain}" src="${location.origin}/js/${parts.join('.')}.js"></script>`;
  if (ext['404'] || ext['tagged-events'] || ext['revenue'] || ext['pageview-props']) s += `\n<script>window.plausible = window.plausible || function() { (window.plausible.q = window.plausible.q || []).push(arguments) }</script>`;
  return s;
}
let tzCache: string[] | null = null;
export function TIMEZONES(): string[] {
  if (!tzCache) { try { tzCache = (Intl as unknown as { supportedValuesOf: (k: string) => string[] }).supportedValuesOf('timeZone'); } catch { tzCache = ['UTC']; } if (!tzCache.includes('UTC')) tzCache.unshift('UTC'); }
  return tzCache;
}
