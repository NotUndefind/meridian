// Point d'entrée : charge les connexions, affiche l'accueil, ouvre une session au double-clic.

import { api, isTauri, errorMessage } from './api.js';
import { toast } from './ui.js';
import { mountHome } from './views/home.js';
import { openConnectionSheet } from './views/connection-sheet.js';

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

/** Point d'accroche de l'espace de travail (Task 8) : pour l'instant, on garde la session et on le signale. */
function showWorkspace(sessionId, connection) {
  state.session = { id: sessionId, connection };
  toast(`Connecté à « ${connection.name} »`, 'green');
}

function init() {
  if (!isTauri) document.documentElement.classList.add('is-browser');
  home = mountHome(appRoot, { onOpen: openConnection, onNew: newConnection });
  reload();
}

init();
