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

/** mode 'current' : sélection non vide → spans recouvrant [from, to) ; sinon [statementAt(from)].
 *  mode 'all' : tous. */
export function statementsToRun(spans, { from, to }, mode) {
  if (mode === 'all') return [...spans];
  if (to > from) return spans.filter((s) => s.start < to && s.end > from);
  const span = statementAt(spans, from);
  return span ? [span] : [];
}

/** Lance les instructions une à une ; s'arrête à la première erreur ou après cancel().
 *  La première instruction est lancée de façon synchrone (cancel() juste après l'appel l'atteint).
 *  Renvoie { promise, cancel() } ; promise → { entries, cancelled }. */
export function runStatements(statements, { runStatement, cancelQuery, onProgress = () => {} }) {
  const entries = [];
  let cancelRequested = false;
  let inFlight = false;
  let cancelSent = false;

  const cancel = () => {
    cancelRequested = true;
    if (inFlight && !cancelSent) {
      cancelSent = true;
      Promise.resolve(cancelQuery()).catch(() => {});
    }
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

/** Ligne de « Messages » d'une instruction exécutée. */
export function messageLine(entry) {
  const head = oneLine(entry.text);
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

const CANCELLED = 'Requête annulée.';

/** Lignes de « Messages » : [{ text, error }] ; « Requête annulée. » en dernier si l'exécution a été annulée. */
export function panelMessages(entries, cancelled) {
  const lines = entries.map((entry) => ({ text: messageLine(entry), error: !entry.ok }));
  if (cancelled || entries.some((e) => !e.ok && e.error?.code === 'cancelled')) lines.push({ text: CANCELLED, error: false });
  return lines;
}

/** Libellé de progression : done instructions terminées sur total. */
export const progressText = (done, total) => `Exécution… ${Math.min(done + 1, total)} / ${total}`;
