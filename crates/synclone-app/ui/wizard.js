// "Add cloud storage" (PLAN.md §6.2): pick, sign in (or use an account
// already signed in), the whole cloud or one folder (D-034), name, done.
const FEATURED = ['drive', 'onedrive', 'drime'];
let service = null; // what drive.service_options returned
let account = null; // the signed-in account the drive will use
let chosen = null; // what drive.check_folder returned
let created = null; // the drive once connected
let signinUrl = null;

function step(name) {
  for (const s of ['where', 'pick', 'other', 'signin', 'what', 'name', 'done']) show(`step-${s}`, s === name);
}

// A failure in plain words. When the service sent technical text as well
// (after "Details:"), it goes under a closed "Details" (O2, D-052).
function fail(id, e) {
  const [plain, ...rest] = errorText(e).split('\n\nDetails: ');
  $(id).textContent = plain;
  if (rest.length) {
    $(id).append(
      el('details', {}, el('summary', { text: 'Details' }), el('div', { class: 'note', text: rest.join('\n\nDetails: ') })),
    );
  }
  show(id, true);
}

async function loadServices() {
  let all = [];
  try {
    all = await rpc('drive.services', { advanced: await invoke('advanced_mode') });
  } catch (e) {
    $('services').replaceChildren(el('div', { class: 'error', text: errorText(e) }));
    return;
  }
  const others = all.filter((s) => !FEATURED.includes(s.type));
  const render = () => {
    const q = $('search').value.trim().toLowerCase();
    const hits = others.filter(
      (s) => !q || s.name.toLowerCase().includes(q) || (s.description || '').toLowerCase().includes(q)
    );
    $('services').replaceChildren(
      ...(hits.length
        ? hits.map((s) =>
            el('button', { 'data-type': s.type, onclick: () => choose(s.type) }, s.name, el('small', { text: s.description }))
          )
        : [el('div', { class: 'empty', text: 'No service matches.' })])
    );
  };
  $('search').oninput = render;
  render();
}

function label(name) {
  const t = name.replace(/_/g, ' ');
  return t.charAt(0).toUpperCase() + t.slice(1);
}

function field(o) {
  const id = `opt-${o.name}`;
  const examples = (o.examples || []).filter((x) => x.value !== '');
  let input;
  if (examples.length > 1 && examples.length <= 30) {
    input = el('select', { id, 'data-option': o.name });
    if (!o.required) input.append(el('option', { value: '', text: '' }));
    for (const x of examples) {
      const opt = el('option', { value: x.value, text: x.help ? `${x.value} — ${x.help}` : x.value });
      if (String(o.default) === x.value) opt.selected = true;
      input.append(opt);
    }
  } else {
    input = el('input', {
      id,
      'data-option': o.name,
      type: o.password ? 'password' : 'text',
      autocomplete: 'off',
      spellcheck: 'false',
      placeholder: o.default !== '' && o.default !== null && o.default !== undefined ? String(o.default) : '',
    });
  }
  return el('div', {}, el('label', { for: id, text: label(o.name) + (o.required ? '' : ' (optional)') }), input, el('div', { class: 'hint', text: o.help || '' }));
}

async function choose(type) {
  try {
    service = await rpc('drive.service_options', { type });
  } catch (e) {
    alert(errorText(e));
    return;
  }
  account = null;
  $('signin-title').textContent = `Sign in to ${service.name}`;
  $('signin-lead').textContent = service.description || '';
  show('browser-box', service.auth === 'browser');
  show('token-box', service.auth === 'token');
  show('signin', service.auth === 'browser');
  show('connect', service.auth !== 'browser');
  show('waiting', false);
  show('signin-error', false);
  $('token').value = '';
  show('token-help', !!service.token_help_url);
  const main = service.options.filter((o) => !o.advanced && service.auth === 'form');
  const adv = service.options.filter((o) => o.advanced || service.auth !== 'form');
  $('form-box').replaceChildren(...main.map(field));
  $('advanced').replaceChildren(...adv.map(field));
  show('advanced-box', adv.length > 0);
  // A copy built without Synclone's Google sign-in (D-036): say so up front.
  $('advanced-box').open = !!service.unavailable;
  if (service.unavailable) fail('signin-error', service.unavailable);
  await loadAccounts(type);
  step('signin');
}

// Accounts already signed in for this service: a second folder needs no new sign-in.
async function loadAccounts(type) {
  let list = [];
  try {
    list = await rpc('drive.accounts', { type });
  } catch (e) {
    list = [];
  }
  const describe = (a) =>
    a.drives.length
      ? `The account used by ${a.drives.map((n) => `“${n}”`).join(', ')}`
      : `The ${service.name} account you signed in to earlier`;
  $('accounts').replaceChildren(
    ...list.map((a) =>
      el('button', { 'data-account': a.remote, onclick: () => useAccount(a.remote) }, describe(a), el('small', { text: 'No need to sign in again' }))
    )
  );
  show('accounts-box', list.length > 0);
}

function useAccount(a) {
  account = a;
  startWhat();
}

function collect() {
  const params = {};
  for (const i of document.querySelectorAll('[data-option]')) {
    const v = i.value.trim();
    if (v !== '') params[i.dataset.option] = v;
  }
  if (service.auth === 'token') params[service.token_option] = $('token').value.trim();
  return params;
}

async function connect() {
  show('signin-error', false);
  const params = collect();
  const missing = service.options.filter((o) => o.required && !o.advanced && !params[o.name]);
  if (service.auth === 'token' && !params[service.token_option]) {
    fail('signin-error', 'Paste your access token first.');
    return;
  }
  if (missing.length) {
    fail('signin-error', `Please fill in: ${missing.map((o) => o.name.replace(/_/g, ' ')).join(', ')}`);
    return;
  }
  for (const b of ['signin', 'connect', 'signin-back']) $(b).disabled = true;
  if (service.auth === 'browser') {
    show('waiting', true);
    show('signin-cancel', true);
  }
  try {
    account = (await invoke('sign_in', { params: { type: service.type, params } })).remote;
    startWhat();
  } catch (e) {
    fail('signin-error', e);
  } finally {
    for (const b of ['signin', 'connect', 'signin-back']) $(b).disabled = false;
    show('waiting', false);
    show('signin-cancel', false);
  }
}

// ---- The whole cloud, or just one folder of it.

function startWhat() {
  $('what-whole').checked = true;
  show('folder-box', false);
  show('what-error', false);
  $('folder-path').value = '';
  step('what');
}

function oneFolder() {
  return $('what-folder').checked;
}

function joinPath(a, b) {
  return a ? `${a}/${b}` : b;
}

async function browse(path) {
  show('what-error', false);
  $('folder-path').value = path;
  const parts = path ? path.split('/') : [];
  const crumbs = [el('a', { 'data-path': '', onclick: () => browse('') }, service.name)];
  parts.forEach((p, i) => {
    const to = parts.slice(0, i + 1).join('/');
    crumbs.push(' / ', el('a', { 'data-path': to, onclick: () => browse(to) }, p));
  });
  $('crumbs').replaceChildren(...crumbs);
  $('folders').replaceChildren(el('div', { class: 'empty', text: 'Loading…' }));
  let r;
  try {
    r = await rpc('drive.folders', { remote: account, path });
  } catch (e) {
    $('folders').replaceChildren(el('div', { class: 'error', text: errorText(e) }));
    return;
  }
  if ($('folder-path').value !== path) return; // the user moved on meanwhile
  $('folders').replaceChildren(
    ...(r.folders.length
      ? r.folders.map((f) => el('button', { 'data-folder': f, onclick: () => browse(joinPath(path, f)) }, f))
      : [el('div', { class: 'empty', text: path ? 'No folders inside this one.' : 'No folders yet.' })])
  );
}

async function whatNext() {
  show('what-error', false);
  const root = oneFolder() ? $('folder-path').value.trim().replace(/^[\\/]+|[\\/]+$/g, '') : '';
  if (oneFolder() && !root) {
    fail('what-error', 'Open the folder to connect, or type its path.');
    return;
  }
  $('what-next').disabled = true;
  try {
    chosen = await rpc('drive.check_folder', { remote: account, root_path: root });
  } catch (e) {
    fail('what-error', e);
    return;
  } finally {
    $('what-next').disabled = false;
  }
  $('name').value = chosen.suggested_name;
  show('name-error', false);
  step('name');
  $('name').focus();
}

async function finish() {
  show('name-error', false);
  const name = $('name').value.trim() || chosen.suggested_name;
  $('finish').disabled = true;
  try {
    created = await rpc('drive.connect', { remote: account, root_path: chosen.root_path, name });
  } catch (e) {
    fail('name-error', e);
    return;
  } finally {
    $('finish').disabled = false;
  }
  $('done-text').textContent = chosen.root_path
    ? `${created.name} is connected. It shows the folder “${chosen.root_path}” of ${service.name}.`
    : `${created.name} is connected. Its folder is ready.`;
  // The folder no longer opens by itself: it covered the wizard. "Open
  // folder" on this page does it (the owner's decision, 29 Nov).
  step('done');
  $('done-folder').focus();
}

window.__TAURI__.event.listen('signin-url', (ev) => {
  signinUrl = ev.payload;
});

for (const t of document.querySelectorAll('.tile[data-type]')) t.onclick = () => choose(t.dataset.type);
$('other-tile').onclick = () => {
  step('other');
  loadServices();
  $('search').focus();
};
$('other-back').onclick = () => step('pick');
$('signin-back').onclick = () => step('pick');
$('signin').onclick = connect;
$('connect').onclick = connect;
$('signin-cancel').onclick = () => rpc('drive.cancel_signin').catch(() => {});
$('signin-again').onclick = () => signinUrl && invoke('open_url', { url: signinUrl });
$('token-help').onclick = () => invoke('open_url', { url: service.token_help_url });
$('what-whole').onchange = () => show('folder-box', false);
$('what-folder').onchange = () => {
  show('folder-box', true);
  browse($('folder-path').value.trim());
};
$('what-next').onclick = whatNext;
$('finish').onclick = finish;
$('name').onkeydown = (e) => {
  // Returning false from a handler would cancel every other keystroke.
  if (e.key === 'Enter') finish();
};
$('done-folder').onclick = () => invoke('open_path', { path: created.folder });
$('done-close').onclick = () => invoke('close_self');
$('add-another').onclick = () => {
  created = null;
  account = null;
  chosen = null;
  step('pick');
};
// First run, before any cloud is added: where the Synclone folder lives
// (retest item 8). Afterwards it cannot change (moving it is not built).
async function startWhere() {
  let s = null;
  try {
    s = await rpc('settings.get');
  } catch (e) {
    s = null;
  }
  if (!s || !s.sync_root_can_change) {
    step('pick');
    return;
  }
  $('where-path').value = s.sync_root;
  step('where');
  showFinal();
  if (s.location_error) {
    // The folder chosen last time could not be used (D-039).
    fail('where-error', s.location_error);
    show('where-retry', false);
  }
  $('where-next').focus();
}

// The folder that will be used for what is typed or chosen: the folder
// itself, or, for a whole drive or a folder already in use, a new
// "Synclone" folder inside it (retest items 8 and 2). `{ path }` or
// `{ reason }` (why neither can be used).
async function finalPath(path) {
  const r = await rpc('location.check', { path });
  if (r.ok) return { path: r.path };
  const inside = `${path.replace(/[\\/]+$/, '')}\\Synclone`;
  const r2 = await rpc('location.check', { path: inside });
  return r2.ok ? { path: r2.path } : { reason: r.reason };
}

// Shown before Next: where the Synclone folder will be.
let whereSeq = 0;
async function showFinal() {
  const seq = ++whereSeq;
  const path = $('where-path').value.trim();
  if (!path) {
    show('where-final', false);
    return null;
  }
  let f;
  try {
    f = await finalPath(path);
  } catch (e) {
    f = { reason: errorText(e) };
  }
  if (seq !== whereSeq) return null;
  if (f.path) {
    $('where-final').textContent = `Your Synclone folder will be: ${f.path}`;
    show('where-final', true);
  } else {
    show('where-final', false);
  }
  return f;
}
let whereTimer = null;
$('where-path').oninput = () => {
  show('where-error', false);
  clearTimeout(whereTimer);
  whereTimer = setTimeout(showFinal, 300);
};

$('where-browse').onclick = async () => {
  show('where-error', false);
  const picked = await invoke('pick_folder', { start: $('where-path').value });
  if (picked) {
    $('where-path').value = picked;
    await showFinal();
  }
};

async function whereNext() {
  show('where-error', false);
  show('where-retry', false);
  for (const b of ['where-next', 'where-browse', 'where-retry']) $(b).disabled = true;
  try {
    const f = await showFinal();
    if (!f) return;
    if (!f.path) {
      fail('where-error', f.reason);
      return;
    }
    const r = await rpc('location.set', { path: f.path });
    if (!r.ok) {
      fail('where-error', r.reason);
      return;
    }
    if (r.changed) {
      show('where-busy', true);
      // The service moves onto the folder by itself (D-039).
      await invoke('wait_service', { path: String(r.path) });
    }
    step('pick');
  } catch (e) {
    // Connecting the folder failed: say so plainly, and offer to try again.
    fail('where-error', e);
    show('where-retry', true);
  } finally {
    show('where-busy', false);
    for (const b of ['where-next', 'where-browse', 'where-retry']) $(b).disabled = false;
  }
}
$('where-next').onclick = whereNext;
$('where-retry').onclick = whereNext;
$('where-path').onkeydown = (e) => {
  if (e.key === 'Enter') whereNext();
};

startWhere();
rpc('drive.service_options', { type: 'drive' })
  .then((f) => {
    if (f.unavailable) document.querySelector(".tile[data-type='drive'] small").textContent = 'Not available in this copy';
  })
  .catch(() => {});
