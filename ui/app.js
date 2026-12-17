const $ = (id) => document.getElementById(id);
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

let lang = 'ro';
let state = null;
let versionInfo = null;
let offeredVersion = null;

const t = (key, vars) => I18N.translate(lang, key, vars);
// Errors from the launcher are either text keys ("err.x") or plain messages.
const msg = (e) => {
  const s = String(e && e.message ? e.message : e);
  return s.startsWith('err.') ? t(s) : s;
};

function showError(e) {
  $('error').textContent = e ? msg(e) : '';
  $('error').hidden = !e;
}

function footerMsg(text) {
  $('update-msg').textContent = text || '';
  $('update-msg').hidden = !text;
}

function applyLang() {
  document.documentElement.lang = lang;
  for (const el of document.querySelectorAll('[data-i18n]')) el.textContent = t(el.dataset.i18n);
  for (const el of document.querySelectorAll('[data-i18n-placeholder]')) el.placeholder = t(el.dataset.i18nPlaceholder);
  for (const b of document.querySelectorAll('.lang-btn')) b.classList.toggle('active', b.dataset.lang === lang);
  render();
  fillVersions();
}

function render() {
  if (!state) return;
  const c = state.community;
  $('community').hidden = !c;
  if (c) $('community').textContent = c.name;
  $('login-form').hidden = !(c && c.has_login);
  $('open-site').hidden = !(c && c.site);
  $('no-community').hidden = !!c;
  $('divider').hidden = !(c && c.has_login);
  $('signed-out').hidden = !!state.account;
  $('signed-in').hidden = !state.account;
  if (state.account) {
    $('name').textContent = state.account.name;
    $('password').value = '';
  }
  $('app-version').textContent = `v${state.version}`;
}

function fillVersions() {
  if (!versionInfo) return;
  const { latest, list, preferred } = versionInfo;
  const current = $('version').value;
  $('version').replaceChildren(...list.map((id) => {
    const o = document.createElement('option');
    o.value = id;
    o.textContent = id === preferred ? `${id} (${t('ui.servers')})` : id === latest ? `${id} (${t('ui.latest')})` : id;
    return o;
  }));
  const saved = state && state.selected_version;
  $('version').value = current || (list.includes(saved) ? saved : preferred || latest);
}

function setBusy(busy) {
  for (const id of ['ms-login', 'logout', 'play', 'version', 'login-submit']) $(id).disabled = busy;
}

for (const b of document.querySelectorAll('.lang-btn')) {
  b.onclick = () => {
    lang = b.dataset.lang;
    invoke('set_lang', { lang });
    showError('');
    footerMsg('');
    applyLang();
  };
}

$('login-form').onsubmit = async (e) => {
  e.preventDefault();
  showError('');
  setBusy(true);
  try { await invoke('login_injector', { username: $('username').value, password: $('password').value }); }
  catch (err) { showError(err); }
  finally { setBusy(false); }
};

$('ms-login').onclick = async () => {
  showError('');
  setBusy(true);
  try { await invoke('login_microsoft'); }
  catch (err) { if (err !== 'err.cancelled') showError(err); }
  finally { setBusy(false); }
};

$('logout').onclick = () => invoke('logout');
$('open-site').onclick = () => invoke('open_site');
$('folder').onclick = () => invoke('open_folder');
$('version').onchange = () => invoke('set_version', { version: $('version').value });

$('play').onclick = async () => {
  showError('');
  setBusy(true);
  try { await invoke('play', { version: $('version').value }); }
  catch (err) { showError(err); setBusy(false); $('status').hidden = true; }
};

async function loadVersions() {
  try { versionInfo = await invoke('list_versions'); fillVersions(); showError(''); }
  catch { showError(t('ui.noVersions')); }
}

listen('state', (e) => {
  const before = state && state.community && state.community.name;
  state = e.payload;
  render();
  // A new community may ask for another Minecraft version.
  if ((state.community && state.community.name) !== before) { $('version').value = ''; loadVersions(); }
});
listen('link-error', (e) => showError(e.payload));
listen('status', (e) => {
  const { key, progress } = e.payload;
  $('status').hidden = false;
  $('status-text').textContent = t(key);
  $('bar-fill').style.width = progress == null ? '100%' : `${Math.round(progress * 100)}%`;
});
listen('game-closed', (e) => {
  setBusy(false);
  $('status').hidden = true;
  if (e.payload) showError(t('ui.gameError', { code: e.payload }));
});

/* ---------- launcher updates ---------- */

function handleUpdate(r, manual) {
  if (r.status === 'available') {
    offeredVersion = r.version;
    $('update-version').textContent = r.version;
    $('update').hidden = false;
    footerMsg('');
  } else if (manual) {
    footerMsg(r.status === 'error' ? r.message : r.status === 'disabled' ? t('ui.updatesOff') : t('ui.upToDate'));
  }
}

$('check-update').onclick = async () => {
  $('check-update').disabled = true;
  footerMsg(t('ui.checking'));
  try { handleUpdate(await invoke('check_update', { manual: true }), true); }
  catch (err) { footerMsg(msg(err)); }
  finally { $('check-update').disabled = false; }
};

$('update-cancel').onclick = () => {
  $('update').hidden = true;
  if (offeredVersion) invoke('dismiss_update', { version: offeredVersion });
};

$('update-install').onclick = async () => {
  showError('');
  $('update-install').disabled = $('update-cancel').disabled = true;
  try { await invoke('install_update'); }
  catch (err) { showError(err); $('status').hidden = true; }
  finally { $('update-install').disabled = $('update-cancel').disabled = false; }
};

/* ---------- start ---------- */

(async () => {
  state = await invoke('get_state');
  if (I18N.languages.includes(state.lang)) lang = state.lang;
  applyLang();
  await loadVersions();
  try { handleUpdate(await invoke('check_update', { manual: false }), false); } catch {}
})();
