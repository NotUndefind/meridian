// Point d'entrée du bundle CodeMirror 6 embarqué (voir scripts/vendor-codemirror.sh).
export { EditorState, EditorSelection, Prec } from '@codemirror/state';
export { EditorView, keymap, lineNumbers, highlightActiveLine, drawSelection, placeholder } from '@codemirror/view';
export { history, defaultKeymap, historyKeymap, indentWithTab } from '@codemirror/commands';
export { syntaxHighlighting, bracketMatching, indentOnInput } from '@codemirror/language';
export { classHighlighter } from '@lezer/highlight';
export { sql, PostgreSQL, MySQL, MariaSQL, SQLite } from '@codemirror/lang-sql';
