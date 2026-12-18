// Modèle d'exécution SQL : choix des instructions, boucle séquentielle, annulation, lignes de « Messages ».
// Pur (testé sans DOM). Les positions sont en unités UTF-16, comme celles de split_sql.
import { formatCount } from './format.js';

const MAX_LABEL = 80;
const plural = (n, word) => `${word}${n > 1 ? 's' : ''}`;

/** spans : [{ start, end, text }] triés ; cursor : position UTF-16 → span ou null.
 *  Un curseur dans un blanc après une instruction désigne cette instruction ; avant la première → la première. */
export function statementAt(spans, cursor) {
  if (!spans.length) return null;
  let found = spans[0];
  for (const span of spans) {
    if (span.start <= cursor) found = span;
    else break;
  }
  return found;
}

/** Texte à découper avant l'exécution : la sélection seule si elle est non vide (mode 'current'),
 *  sinon tout le texte. → { sql, selected }. Exécuter le texte sélectionné, et non les instructions
 *  entières qui le recoupent : vérifier une sous-requête ne lance jamais le DELETE qui l'entoure. */
export function runSource(text, { from, to }, mode) {
  if (mode === 'current' && to > from) return { sql: text.slice(from, to), selected: true };
  return { sql: text, selected: false };
}

/** spans : découpage de runSource(...).sql. Sélection non vide → tous (ils viennent de la sélection) ;
 *  curseur seul → [statementAt(from)] ; mode 'all' : tous. */
export function statementsToRun(spans, { from, to }, mode) {
  if (mode === 'all' || to > from) return [...spans];
  const span = statementAt(spans, from);
  return span ? [span] : [];
}

export const CANCEL_RETRY_MS = 250;

/** Lance les instructions une à une ; s'arrête à la première erreur ou après cancel().
 *  La première instruction est lancée de façon synchrone (cancel() juste après l'appel l'atteint).
 *  cancel() envoie cancelQuery tout de suite puis toutes les `retryMs` tant que l'instruction en vol
 *  n'est pas terminée : une demande qui arrive avant que l'instruction tourne (canal en cours
 *  d'ouverture, entre deux étapes) ne fait rien côté Rust et serait sinon perdue.
 *  Renvoie { promise, cancel() } ; promise → { entries, cancelled }. */
export function runStatements(statements, {
  runStatement, cancelQuery, onProgress = () => {},
  retryMs = CANCEL_RETRY_MS, setInterval = globalThis.setInterval, clearInterval = globalThis.clearInterval,
}) {
  const entries = [];
  let cancelRequested = false;
  let inFlight = false;
  let retry = null;

  const sendCancel = () => {
    try {
      Promise.resolve(cancelQuery()).catch(() => {});
    } catch {
      // Échec ignoré, comme un rejet : le renvoi suivant retentera.
    }
  };
  const stopRetry = () => {
    if (retry !== null) clearInterval(retry);
    retry = null;
  };

  const cancel = () => {
    cancelRequested = true;
    if (!inFlight) return;
    sendCancel();
    if (retry === null) retry = setInterval(sendCancel, retryMs);
  };

  const loop = async () => {
    for (const statement of statements) {
      if (cancelRequested) break;
      const index = entries.length + 1;
      let entry;
      inFlight = true;
      try {
        entry = { index, text: statement.text, ok: true, result: await runStatement(statement.text) };
      } catch (error) {
        entry = { index, text: statement.text, ok: false, error };
      } finally {
        inFlight = false;
        stopRetry();
      }
      entries.push(entry);
      onProgress(entry, statements.length);
      if (!entry.ok) break;
    }
    return { entries, cancelled: cancelRequested };
  };

  return { promise: loop(), cancel };
}

function oneLine(text) {
  const flat = text.replace(/\s+/g, ' ').trim();
  return flat.length > MAX_LABEL ? `${flat.slice(0, MAX_LABEL)}…` : flat;
}

const CANCELLED = 'Requête annulée.';
const isCancelled = (entry) => !entry.ok && entry.error?.code === 'cancelled';

/** Ligne de « Messages » d'une instruction exécutée. */
export function messageLine(entry) {
  const head = oneLine(entry.text);
  if (isCancelled(entry)) return `${head} — ${CANCELLED}`;
  if (!entry.ok) return `${head} — erreur : ${entry.error?.message ?? 'erreur inconnue'}`;
  const { columns, rows, total_rows: total, affected, elapsed_ms: elapsed } = entry.result;
  if (columns.length === 0) {
    const n = affected ?? 0;
    return `${head} — ${formatCount(n)} ${plural(n, 'ligne')} ${n > 1 ? 'modifiées' : 'modifiée'} · ${elapsed} ms`;
  }
  const kept = rows.length;
  const count = total === kept
    ? `${formatCount(kept)} ${plural(kept, 'ligne')}`
    : `${formatCount(kept)} ${plural(kept, 'ligne')} sur ${formatCount(total)}`;
  return `${head} — ${count} · ${elapsed} ms`;
}

/** Sous-onglets : entrées réussies avec colonnes → [{ label: 'Résultat n', entry }]. */
export function resultTabs(entries) {
  return entries
    .filter((e) => e.ok && e.result.columns.length > 0)
    .map((entry, i) => ({ label: `Résultat ${i + 1}`, entry }));
}

/** Lignes de « Messages » : [{ text, error }]. Une instruction annulée apparaît une fois (« … — Requête annulée. »,
 *  pas en erreur) ; annulation arrivée après la fin de l'instruction en cours : « Requête annulée. » en dernier. */
export function panelMessages(entries, cancelled) {
  const lines = entries.map((entry) => ({ text: messageLine(entry), error: !entry.ok && !isCancelled(entry) }));
  if (cancelled && !entries.some(isCancelled)) lines.push({ text: CANCELLED, error: false });
  return lines;
}

/** Libellé de progression : done instructions terminées sur total. */
export const progressText = (done, total) => `Exécution… ${Math.min(done + 1, total)} / ${total}`;
