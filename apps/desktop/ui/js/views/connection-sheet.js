// Feuille de connexion (création / modification) : import d'URL, nom, moteur, réseau ou fichier, groupe, couleur.

import { api, errorMessage } from '../api.js';
import { h, button, openSheet, toast } from '../ui.js';
import { createGroupOnce } from '../connections-model.js';
import { hostTrust } from './host-key-sheet.js';
import { withHostTrust, CANCELLED } from '../host-trust.js';
import {
  DEFAULT_PORTS, DEFAULT_SSH_PORT, emptyForm, setSshAuth, formFromConnection, validateForm, connectionFromForm, formFromParsedUrl,
} from '../connection-form.js';

/** Couleurs vives de tokens.css (enregistrées par nom, rendues via var(--nom) pour suivre le thème). */
export const COLORS = [
  ['red', 'Rouge'], ['orange', 'Orange'], ['ochre', 'Ocre'], ['green', 'Vert'], ['teal', 'Bleu canard'], ['violet', 'Violet'],
];
const COLOR_NAMES = new Set(COLORS.map(([name]) => name));

/** Valeur CSS de la pastille d'une connexion, ou null si aucune couleur (connue). */
export const colorValue = (name) => (COLOR_NAMES.has(name) ? `var(--${name})` : null);

const ENGINES = [['postgres', 'PostgreSQL'], ['mysql', 'MySQL'], ['sqlite', 'SQLite']];
const NEW_GROUP = '__new__';
const SSL_MODES = [['off', 'Désactivé'], ['verify', 'Requis, certificat vérifié'], ['no_verify', 'Requis, sans vérification']];

/**
 * Ouvre la feuille → connexion enregistrée, ou null si annulée.
 * `connection` : connexion à modifier (sinon nouvelle) ; `focusUrl` : focalise « Importer une URL ».
 */
export function openConnectionSheet({ groups, connection = null, focusUrl = false }) {
  const editing = Boolean(connection);
  const title = editing ? 'Modifier la connexion' : 'Nouvelle connexion';
  return openSheet((close) => {
    const form = connection ? formFromConnection(connection) : emptyForm('postgres');
    let busy = false;
    // Si l'enregistrement de la connexion échoue, un nouvel essai réutilise le groupe déjà créé.
    const newGroupId = createGroupOnce(api.saveGroup);

    const text = (key, id, attrs = {}) => {
      const input = h('input', { class: 'field-input', id, type: 'text', autocomplete: 'off', spellcheck: false, ...attrs });
      input.value = form[key];
      input.addEventListener('input', () => { form[key] = input.value; clearError(key); });
      return input;
    };
    const errorEls = {};
    const errorLine = (key) => (errorEls[key] = h('p', { class: 'field-error', role: 'alert', hidden: true }));
    const clearError = (key) => { if (errorEls[key]) errorEls[key].hidden = true; };
    const showErrors = (errors) => {
      for (const [key, el] of Object.entries(errorEls)) {
        el.hidden = !errors[key];
        el.textContent = errors[key] ?? '';
      }
      const first = Object.keys(errors)[0];
      if (first) document.getElementById(`c-${first}`)?.focus();
    };

    // --- Import d'URL ---
    const urlInput = h('input', {
      class: 'field-input', id: 'c-url', type: 'text', autocomplete: 'off', spellcheck: false,
      placeholder: 'postgres://utilisateur:mot-de-passe@hôte:5432/base', autofocus: focusUrl,
    });
    const nameInput = text('name', 'c-name', { placeholder: 'Ma base', autofocus: !focusUrl });
    const hostInput = text('host', 'c-host', { placeholder: 'localhost' });
    const portInput = text('port', 'c-port', { inputMode: 'numeric', placeholder: String(DEFAULT_PORTS.postgres) });
    const userInput = text('user', 'c-user');
    const passwordInput = h('input', {
      class: 'field-input', id: 'c-password', type: 'password', autocomplete: 'new-password', spellcheck: false,
      placeholder: editing ? 'Inchangé' : '',
    });
    passwordInput.addEventListener('input', () => { form.password = passwordInput.value; form.passwordTouched = true; });
    const databaseInput = text('database', 'c-database');
    const sslInput = h('select', { class: 'select', id: 'c-ssl' },
      SSL_MODES.map(([value, label]) => h('option', { value }, label)));
    const sslHint = h('p', { class: 'field-hint', hidden: true }, 'Le trafic est chiffré, mais l\'identité du serveur n\'est pas vérifiée.');
    sslInput.addEventListener('change', () => { form.ssl = sslInput.value; sync(); });

    // --- Tunnel SSH ---
        const sshCheck = h('input', { type: 'checkbox', id: 'c-ssh' });
    sshCheck.addEventListener('change', () => { form.ssh = sshCheck.checked; sync(); });
    const sshHostInput = text('sshHost', 'c-sshHost', { placeholder: 'bastion.exemple.com' });
    const sshPortInput = text('sshPort', 'c-sshPort', { inputMode: 'numeric', placeholder: String(DEFAULT_SSH_PORT) });
    const sshUserInput = text('sshUser', 'c-sshUser');
    const secretInput = (id, label) => {
      const input = h('input', {
        class: 'field-input', id, type: 'password', autocomplete: 'new-password', spellcheck: false,
        'aria-label': label,
      });
      input.addEventListener('input', () => { form.sshSecret = input.value; form.sshSecretTouched = true; });
      return input;
    };
    const sshPasswordInput = secretInput('c-sshSecret', 'Mot de passe SSH');
    const sshPassphraseInput = secretInput('c-sshPassphrase', 'Phrase secrète');
    const sshKeyInput = text('sshKeyPath', 'c-sshKeyPath', { placeholder: '~/.ssh/id_ed25519' });
    const SSH_AUTHS = [['password', 'Mot de passe'], ['key', 'Clé privée']];
    const sshAuthBtns = SSH_AUTHS.map(([value, label]) => {
      const b = h('button', { type: 'button', class: 'seg-btn', role: 'radio', 'aria-checked': 'false' }, label);
      b.addEventListener('click', () => { Object.assign(form, setSshAuth(form, value)); sync(); });
      return b;
    });
    const sshAuthSeg = h('div', { class: 'segmented', role: 'radiogroup', 'aria-label': 'Méthode SSH' }, sshAuthBtns);
    const chooseKey = async () => {
      try {
        const path = await api.pickSshKey();
        if (!path) return;
        form.sshKeyPath = path;
        clearError('sshKeyPath');
        sync();
      } catch (err) {
        toast(errorMessage(err), 'red');
      }
    };
    const sshPasswordField = h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-sshSecret' }, 'Mot de passe SSH'), sshPasswordInput);
    const sshKeyField = h('div', null,
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-sshKeyPath' }, 'Clé privée'),
        h('div', { class: 'field-row' }, sshKeyInput, button('Choisir…', { onClick: chooseKey })), errorLine('sshKeyPath')),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-sshPassphrase' }, 'Phrase secrète'), sshPassphraseInput));
    const sshFields = h('div', { class: 'ssh-block' },
      h('div', { class: 'field-split' },
        h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-sshHost' }, 'Hôte SSH'), sshHostInput, errorLine('sshHost')),
        h('div', { class: 'field field--port' }, h('label', { class: 'field-label', for: 'c-sshPort' }, 'Port'), sshPortInput, errorLine('sshPort'))),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-sshUser' }, 'Utilisateur SSH'), sshUserInput, errorLine('sshUser')),
      h('div', { class: 'field' }, h('span', { class: 'field-label' }, 'Authentification'), h('div', null, sshAuthSeg)),
      sshPasswordField,
      sshKeyField);
    const fileInput = h('input', { class: 'field-input', id: 'c-file', type: 'text', readOnly: true, placeholder: 'Aucun fichier choisi', tabIndex: -1 });

    const fillUrl = async () => {
      const url = urlInput.value.trim();
      if (!url) { urlInput.focus(); return; }
      try {
        const parsed = await api.parseConnectionUrl(url);
        Object.assign(form, formFromParsedUrl(form, parsed));
        urlInput.value = '';
        sync();
        showErrors({});
        toast('Formulaire rempli depuis l\'URL', 'green');
      } catch (err) {
        toast(errorMessage(err), 'red');
      }
    };
    urlInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); fillUrl(); } });

    // --- Moteur ---
    const engineBtns = ENGINES.map(([value, label]) => {
      const b = h('button', { type: 'button', class: 'seg-btn', role: 'radio', 'aria-checked': 'false' }, label);
      b.addEventListener('click', () => { form.engine = value; sync(); });
      return b;
    });
    const engines = h('div', { class: 'segmented', role: 'radiogroup', 'aria-label': 'Moteur' }, engineBtns);

    const networkBlock = h('div', null,
      h('div', { class: 'field-split' },
        h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-host' }, 'Hôte'), hostInput, errorLine('host')),
        h('div', { class: 'field field--port' }, h('label', { class: 'field-label', for: 'c-port' }, 'Port'), portInput, errorLine('port'))),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-user' }, 'Utilisateur'), userInput),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-password' }, 'Mot de passe'), passwordInput),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-database' }, 'Base'), databaseInput),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-ssl' }, 'SSL'),
        h('span', { class: 'select-wrap' }, sslInput), sslHint),
      h('label', { class: 'check', for: 'c-ssh' }, sshCheck, 'Tunnel SSH'),
      sshFields);

    const chooseFile = async () => {
      try {
        const path = await api.pickSqliteFile();
        if (!path) return;
        form.file = path;
        clearError('file');
        sync();
      } catch (err) {
        toast(errorMessage(err), 'red');
      }
    };
    const fileBlock = h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-file' }, 'Fichier'),
      h('div', { class: 'field-row' }, fileInput, button('Choisir…', { onClick: chooseFile })), errorLine('file'));

    /** Reporte l'état du formulaire dans les champs (moteur, import d'URL…). */
    function sync() {
      engineBtns.forEach((b, i) => b.setAttribute('aria-checked', String(ENGINES[i][0] === form.engine)));
      const sqlite = form.engine === 'sqlite';
      networkBlock.hidden = sqlite;
      fileBlock.hidden = !sqlite;
      portInput.placeholder = String(DEFAULT_PORTS[form.engine] ?? '');
      nameInput.value = form.name;
      hostInput.value = form.host;
      portInput.value = form.port;
      userInput.value = form.user;
      passwordInput.value = form.passwordTouched ? form.password : '';
      databaseInput.value = form.database;
      sslInput.value = form.ssl;
      sslHint.hidden = form.ssl !== 'no_verify';
      sshCheck.checked = form.ssh;
      sshFields.hidden = !form.ssh;
      sshHostInput.value = form.sshHost;
      sshPortInput.value = form.sshPort;
      sshUserInput.value = form.sshUser;
      sshKeyInput.value = form.sshKeyPath;
      const key = form.sshAuth === 'key';
      sshAuthBtns.forEach((b, i) => b.setAttribute('aria-checked', String(SSH_AUTHS[i][0] === form.sshAuth)));
      sshPasswordField.hidden = key;
      sshKeyField.hidden = !key;
      const secret = form.sshSecretTouched ? form.sshSecret : '';
      sshPasswordInput.value = secret;
      sshPassphraseInput.value = secret;
      // « Inchangé » seulement si le secret enregistré sera conservé.
      const kept = editing && form.sshAuthOriginal != null && !form.sshSecretTouched;
      sshPasswordInput.placeholder = kept ? 'Inchangé' : '';
      sshPassphraseInput.placeholder = kept ? 'Inchangé' : '';
      fileInput.value = form.file;
      fileInput.title = form.file;
    }

    // --- Groupe et couleur ---
    const groupSelect = h('select', { class: 'select', id: 'c-group' },
      h('option', { value: '' }, 'Aucun'),
      groups.map((g) => h('option', { value: g.id }, g.name)),
      h('option', { value: NEW_GROUP }, 'Nouveau groupe…'));
    groupSelect.value = form.group_id ?? '';
    if (groupSelect.value !== (form.group_id ?? '')) groupSelect.value = '';
    const groupName = h('input', { class: 'field-input', type: 'text', placeholder: 'Nom du nouveau groupe', 'aria-label': 'Nom du nouveau groupe', autocomplete: 'off', spellcheck: false, hidden: true });
    groupSelect.addEventListener('change', () => {
      groupName.hidden = groupSelect.value !== NEW_GROUP;
      if (!groupName.hidden) groupName.focus();
    });

    const swatches = h('div', { class: 'swatches', role: 'radiogroup', 'aria-label': 'Couleur' });
    const swatch = (value, label) => {
      const b = h('button', {
        type: 'button', class: `swatch${value ? '' : ' swatch--none'}`, role: 'radio', 'aria-label': label, title: label,
        'aria-checked': String(value === form.color), style: value ? `--dot: var(--${value})` : null,
      });
      b.addEventListener('click', () => {
        form.color = value;
        for (const sw of swatches.children) sw.setAttribute('aria-checked', String(sw === b));
      });
      return b;
    };
    swatches.append(swatch(null, 'Aucune couleur'), ...COLORS.map(([value, label]) => swatch(value, label)));

    // --- Actions ---
    const submitBtn = h('button', { type: 'submit', class: 'btn btn--primary' }, 'Enregistrer');
    const testBtn = button('Tester', { onClick: () => testIt() });
    const setBusy = (value) => { busy = value; submitBtn.disabled = value; testBtn.disabled = value; };

    const prepare = () => {
      const errors = validateForm(form);
      showErrors(errors);
      if (Object.keys(errors).length) return null;
      return connectionFromForm(form);
    };

    async function testIt() {
      if (busy) return;
      const payload = prepare();
      if (!payload) return;
      setBusy(true);
      testBtn.textContent = 'Test…';
      try {
        await withHostTrust(
          () => api.testConnection(payload.connection, payload.password, payload.sshSecret), hostTrust);
        toast('Connexion réussie', 'green');
      } catch (err) {
        toast(errorMessage(err), err?.code === CANCELLED ? 'orange' : 'red');
      } finally {
        testBtn.textContent = 'Tester';
        setBusy(false);
      }
    }

    async function submit() {
      if (busy) return;
      const payload = prepare();
      if (!payload) return;
      const newGroup = groupSelect.value === NEW_GROUP ? groupName.value.trim() : null;
      if (groupSelect.value === NEW_GROUP && !newGroup) { toast('Donne un nom au groupe.', 'orange'); groupName.focus(); return; }
      setBusy(true);
      try {
        payload.connection.group_id = newGroup ? await newGroupId(newGroup) : groupSelect.value || null;
        close(await api.saveConnection(payload.connection, payload.password, payload.sshSecret));
      } catch (err) {
        toast(errorMessage(err), 'red');
        setBusy(false);
      }
    }

    sync();
    return h('form', { class: 'sheet-body', novalidate: true, onSubmit: (e) => { e.preventDefault(); submit(); } },
      h('h2', { class: 'sheet-title' }, title),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-url' }, 'Importer une URL'),
        h('div', { class: 'field-row' }, urlInput, button('Remplir', { onClick: fillUrl }))),
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-name' }, 'Nom'), nameInput),
      h('div', { class: 'field' }, h('span', { class: 'field-label' }, 'Moteur'), h('div', null, engines)),
      networkBlock,
      fileBlock,
      h('div', { class: 'field' }, h('label', { class: 'field-label', for: 'c-group' }, 'Groupe'),
        h('span', { class: 'select-wrap' }, groupSelect), groupName),
      h('div', { class: 'field' }, h('span', { class: 'field-label' }, 'Couleur'), swatches),
      h('div', { class: 'sheet-actions' }, testBtn, h('span', { class: 'spacer' }), button('Annuler', { onClick: () => close(null) }), submitBtn));
  }, { label: title });
}
