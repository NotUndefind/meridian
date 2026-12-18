// Sélection rectangulaire de cellules (ancre + extrémité mobile). Pur, sans DOM.

export function createSelection() {
  let anchor = null; // { row, col }
  let focus = null;
  const listeners = new Set();
  const emit = () => listeners.forEach((cb) => cb());

  return {
    select(row, col) { anchor = { row, col }; focus = { row, col }; emit(); },
    extend(row, col) {
      if (!anchor) anchor = { row, col };
      focus = { row, col };
      emit();
    },
    selectAll(rowCount, colCount) {
      if (rowCount > 0 && colCount > 0) {
        anchor = { row: 0, col: 0 };
        focus = { row: rowCount - 1, col: colCount - 1 };
      } else {
        anchor = focus = null;
      }
      emit();
    },
    clear() { anchor = focus = null; emit(); },
    get rect() {
      if (!anchor) return null;
      return {
        top: Math.min(anchor.row, focus.row),
        left: Math.min(anchor.col, focus.col),
        bottom: Math.max(anchor.row, focus.row),
        right: Math.max(anchor.col, focus.col),
      };
    },
    has(row, col) {
      const r = this.rect;
      return r !== null && row >= r.top && row <= r.bottom && col >= r.left && col <= r.right;
    },
    get anchorRow() { return anchor ? anchor.row : null; },
    onChange(cb) { listeners.add(cb); return () => listeners.delete(cb); },
  };
}
