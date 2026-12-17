// Petits utilitaires DOM partagés : h(), boutons, feuilles, toasts (repris de constellation).
// Pas d'innerHTML : tout texte passe par des nœuds texte (noms de connexions = données utilisateur).

/** h('div', { class: 'x', onClick }, 'texte', enfant) */
export function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v == null || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'dataset') Object.assign(el.dataset, v);
    else if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2).toLowerCase(), v);
    else if (typeof v !== 'string' && k in el) el[k] = v;
    else el.setAttribute(k, v === true ? '' : v);
  }
  append(el, kids);
  return el;
}

/** Remplace le contenu en ignorant null/false. */
export function fill(el, ...kids) { el.replaceChildren(); append(el, kids); return el; }

function append(el, kids) {
  for (const k of kids.flat(Infinity)) {
    if (k == null || k === false) continue;
    el.append(k instanceof Node ? k : document.createTextNode(String(k)));
  }
}

export function button(text, { variant = 'secondary', onClick, size, attrs = {} } = {}) {
  return h('button', { type: 'button', class: `btn btn--${variant}${size ? ' btn--' + size : ''}`, onClick, ...attrs }, text);
}

// ---------- Feuille modale (style sheet macOS) ----------
export function openSheet(build, { label = 'Feuille' } = {}) {
  return new Promise((resolve) => {
    const dlg = h('dialog', { class: 'sheet', 'aria-label': label });
    let done = false;
    const close = (value = null) => {
      if (done) return; done = true;
      dlg.classList.add('is-closing');
      const end = () => { dlg.close(); dlg.remove(); resolve(value); };
      matchMedia('(prefers-reduced-motion: reduce)').matches ? end() : setTimeout(end, 160);
    };
    dlg.addEventListener('cancel', (e) => { e.preventDefault(); close(null); });
    dlg.append(build(close, dlg));
    document.body.append(dlg);
    dlg.showModal();
    (dlg.querySelector('[autofocus]') || dlg.querySelector('.btn--primary'))?.focus();
  });
}

// ---------- Toasts ----------
export function toast(message, tone = 'neutral') {
  const box = document.getElementById('toasts');
  const t = h('div', { class: `toast toast--${tone}` }, message);
  box.append(t);
  setTimeout(() => { t.classList.add('is-leaving'); setTimeout(() => t.remove(), 250); }, 3200);
}
