// Point d'entrée : charge les connexions, affiche l'accueil, ouvre une session au double-clic
// puis bascule vers l'espace de travail ; la déconnexion ramène à l'accueil.

import { api, isTauri, errorMessage } from './api.js';
import { toast } from './ui.js';
import { confirmDelete } from './views/confirm-sheet.js';
import { hostTrust } from './views/host-key-sheet.js';
import { withHostTrust, CANCELLED } from './host-trust.js';
import { mountHome } from './views/home.js';
import { openConnectionSheet } from './views/connection-sheet.js';
import { mountWorkspace } from './views/workspace.js';
import { loadIcons } from './icons.js';
import { loadSettings } from './views/settings-sheet.js';

const state = { connections: [], groups: [], session: null };
const appRoot = document.getElementById('app');
let home;

async function reload() {
  try {
    [state.connections, state.groups] = await Promise.all([api.listConnections(), api.listGroups()]);
  } catch (err) {
    toast(errorMessage(err), 'red');
  }
  home.render(state.connections, state.groups);
}

async function newConnection(options = {}) {
  const saved = await openConnectionSheet({ groups: state.groups, ...options });
  if (!saved) return;
  toast(`Connexion « ${saved.name} » enregistrée`, 'green');
  await reload();
}

const importUrl = () => newConnection({ focusUrl: true });
const editConnection = (connection) => newConnection({ connection });

async function copyUrl(connection, withPassword) {
  try {
    await navigator.clipboard.writeText(await api.connectionUrl(connection.id, withPassword));
    toast('URL copiée', 'green');
  } catch (err) {
    toast(errorMessage(err), 'red');
  }
}

async function deleteConnection(connection) {
  if (!(await confirmDelete(connection))) return;
  try {
    await api.deleteConnection(connection.id);
    toast(`Connexion « ${connection.name} » supprimée`, 'green');
  } catch (err) {
    toast(errorMessage(err), 'red');
  }
  await reload();
}

let opening = false;
async function openConnection(connection) {
  if (opening) return;
  opening = true;
  home.setBusy(connection.id);
  try {
    const sessionId = await withHostTrust(() => api.connect(connection.id), hostTrust);
    showWorkspace(sessionId, connection);
  } catch (err) {
    if (err?.code === CANCELLED) toast(errorMessage(err), 'orange');
    else toast(`Connexion impossible : ${errorMessage(err)}`, 'red');
  } finally {
    opening = false;
    home.setBusy(null);
  }
}

async function showWorkspace(sessionId, connection) {
  state.session = { id: sessionId, connection };
  await mountWorkspace(appRoot, { sessionId, connection, onDisconnect: showHome });
}

function showHome() {
  state.session = null;
  home = mountHome(appRoot, {
    onOpen: openConnection, onNew: () => newConnection(), onImport: importUrl,
    onEdit: editConnection, onCopyUrl: copyUrl, onDelete: deleteConnection,
  });
  reload();
}

async function init() {
  if (!isTauri) document.documentElement.classList.add('is-browser');
  loadIcons();
  await loadSettings(); // jamais d'erreur : valeurs par défaut en cas de souci
  showHome();
}

init();
