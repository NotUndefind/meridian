// Petits utilitaires DOM partagés : h(), boutons, feuilles, toasts (repris de constellation).
// Pas d'innerHTML : tout texte passe par des nœuds texte (noms de connexions = données utilisateur).

const NON_TEXT_INPUTS = new Set(['checkbox', 'radio', 'file', 'range', 'color', 'button', 'submit', 'reset', 'hidden', 'image']);

/** Attributs par défaut d'un champ de texte : sans eux, macOS met une majuscule au premier mot
 *  (« app » devient « App ») et corrige les noms d'utilisateur, de base ou les valeurs de filtre. */
export function textFieldDefaults(tag, props = {}) {
  const isText = tag === 'textarea' || (tag === 'input' && !NON_TEXT_INPUTS.has(props.type ?? 'text'));
  return isText ? { autocapitalize: 'off', autocorrect: 'off', spellcheck: 'false' } : {};
}

/** h('div', { class: 'x', onClick }, 'texte', enfant) — `false` ou null retire l'attribut,
 *  sauf spellcheck: false, qui doit s'écrire spellcheck="false" pour couper la vérification. */
export function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  const all = { ...textFieldDefaults(tag, props || {}), ...props };
  if (all.spellcheck === false) all.spellcheck = 'false';
  for (const [k, v] of Object.entries(all)) {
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

/** Toast qui reste jusqu'à finish()/close() : texte mis à jour, un bouton d'action facultatif. */
export function persistentToast(message, { actionLabel, onAction, tone = 'neutral' } = {}) {
  const box = document.getElementById('toasts');
  const text = h('span', { class: 'toast-text' }, message);
  const action = actionLabel ? button(actionLabel, { size: 'sm', onClick: () => onAction?.() }) : null;
  if (action) action.classList.add('toast-action');
  const t = h('div', { class: `toast toast--${tone}`, role: 'status' }, text, action);
  box.append(t);
  const close = () => { t.classList.add('is-leaving'); setTimeout(() => t.remove(), 250); };
  return {
    update(next) { text.textContent = next; },
    close,
    /** Remplace le contenu par un message final, retiré après quelques secondes. */
    finish(next, nextTone = 'neutral') {
      text.textContent = next;
      action?.remove();
      t.className = `toast toast--${nextTone}`;
      setTimeout(close, 3200);
    },
  };
}
