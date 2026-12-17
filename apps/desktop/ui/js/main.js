// Point d'entrée : charge les connexions, affiche l'accueil, ouvre une session au double-clic
// puis bascule vers l'espace de travail ; la déconnexion ramène à l'accueil.

import { api, isTauri, errorMessage } from './api.js';
import { toast } from './ui.js';
import { mountHome } from './views/home.js';
import { openConnectionSheet } from './views/connection-sheet.js';
import { mountWorkspace } from './views/workspace.js';
import { loadIcons } from './icons.js';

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

async function newConnection() {
  const saved = await openConnectionSheet({ groups: state.groups });
  if (!saved) return;
  toast(`Connexion « ${saved.name} » enregistrée`, 'green');
  await reload();
}

let opening = false;
async function openConnection(connection) {
  if (opening) return;
  opening = true;
  home.setBusy(connection.id);
  try {
    const sessionId = await api.connect(connection.id);
    showWorkspace(sessionId, connection);
  } catch (err) {
    toast(`Connexion impossible : ${errorMessage(err)}`, 'red');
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
  home = mountHome(appRoot, { onOpen: openConnection, onNew: newConnection });
  reload();
}

function init() {
  if (!isTauri) document.documentElement.classList.add('is-browser');
  loadIcons();
  showHome();
}

init();
