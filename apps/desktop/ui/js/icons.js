// Icônes Lucide (https://lucide.dev, licence ISC) : sous-ensemble dans vendor/lucide/lucide.json,
// chargé une fois (même mécanisme que constellation). SVG construits nœud par nœud, sans innerHTML.

const SVG_NS = 'http://www.w3.org/2000/svg';
let icons = {};
let loading;

export function loadIcons() {
  loading ??= fetch('vendor/lucide/lucide.json')
    .then((res) => res.json())
    .then((data) => { icons = data.icons; })
    .catch((err) => console.error('Icônes Lucide indisponibles', err));
  return loading;
}

/** <svg class="icon"> de l'icône `name` (vide si inconnue). */
export function icon(name, size = 16) {
  const svg = document.createElementNS(SVG_NS, 'svg');
  const attrs = {
    class: 'icon', width: size, height: size, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor',
    'stroke-width': 1.75, 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true', focusable: 'false',
  };
  for (const [k, v] of Object.entries(attrs)) svg.setAttribute(k, String(v));
  for (const [tag, props] of icons[name] || []) {
    const child = document.createElementNS(SVG_NS, tag);
    for (const [k, v] of Object.entries(props)) child.setAttribute(k, v);
    svg.append(child);
  }
  return svg;
}
