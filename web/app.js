const $ = id => document.getElementById(id);
const model = {
  profiles: [], profile: null, bucket: '', prefix: '', history: [],
  entries: [], cursor: null, listedCursors: new Set(), selected: null, checked: new Set(), filtering: '',
  sort: 'name', ascending: true, grid: false, details: innerWidth > 730, loading: false,
  generation: 0, error: '', transfers: [], transferOpen: true,
};

function element(tag, className = '', text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function icon(name) {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  const use = document.createElementNS(ns, 'use');
  svg.setAttribute('class', 'icon');
  svg.setAttribute('aria-hidden', 'true');
  use.setAttribute('href', '/icons.svg#' + name);
  svg.append(use);
  return svg;
}

function button(label, classes, action, glyph) {
  const node = element('button', classes);
  node.type = 'button';
  if (glyph) node.append(icon(glyph));
  if (label) node.append(document.createTextNode(label));
  node.addEventListener('click', action);
  return node;
}

function iconButton(label, glyph, action) {
  const node = button('', 'icon-button', action, glyph);
  node.setAttribute('aria-label', label);
  node.title = label;
  return node;
}

for (const node of document.querySelectorAll('[data-icon]')) node.append(icon(node.dataset.icon));
for (const node of document.querySelectorAll('[data-close]')) {
  node.addEventListener('click', () => node.closest('dialog').close());
}

const systemTheme = matchMedia('(prefers-color-scheme: dark)');
const themeToggle = $('theme-toggle');
let themePreference;
try {
  const savedTheme = localStorage.getItem('s3ui-theme');
  if (savedTheme === 'light' || savedTheme === 'dark') themePreference = savedTheme;
} catch { /* The system setting is available if browser storage is restricted. */ }

function applyTheme() {
  const dark = themePreference ? themePreference === 'dark' : systemTheme.matches;
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  themeToggle.replaceChildren(icon(dark ? 'sun' : 'moon'));
  themeToggle.setAttribute('aria-pressed', String(dark));
  themeToggle.title = dark ? 'Switch to light mode' : 'Switch to dark mode';
}

themeToggle.onclick = () => {
  themePreference = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
  try { localStorage.setItem('s3ui-theme', themePreference); } catch {}
  applyTheme();
};
systemTheme.addEventListener('change', applyTheme);
applyTheme();

function url(path, query) {
  const params = new URLSearchParams(Object.entries(query ?? {}).filter(([, value]) => value != null && value !== ''));
  return path + (params.size ? '?' + params.toString() : '');
}

async function api(path, query, options) {
  const response = await fetch(url(path, query), {
    ...options,
    headers: {'X-S3UI': '1', ...(options?.body ? {'Content-Type': 'application/json'} : {})},
  });
  const result = response.status === 204 ? null : await response.json();
  if (!response.ok) throw new Error(result?.error || 'The request failed.');
  return result;
}

const workspaceDialog = $('workspace-dialog');
const workspaceContent = $('workspace-content');
const breadcrumbs = $('breadcrumbs');
function showCurrentCrumb() {
  breadcrumbs.scrollLeft = breadcrumbs.scrollWidth;
}
new ResizeObserver(showCurrentCrumb).observe(breadcrumbs);

let folderPins = [];
try {
  const saved = JSON.parse(localStorage.getItem('s3ui-folder-pins') || '[]');
  if (Array.isArray(saved)) folderPins = saved.filter(pin => typeof pin?.id === 'string' &&
    typeof pin.bucket === 'string' && typeof pin.prefix === 'string');
} catch { /* Pinned folders are available for this session. */ }

function storePins() {
  try { localStorage.setItem('s3ui-folder-pins', JSON.stringify(folderPins)); } catch {}
  renderPins();
  renderLocation();
}

function isCurrentPin({id, bucket, prefix}) {
  return id === model.profile?.id && bucket === model.bucket && prefix === model.prefix;
}

function updatePinSelection() {
  for (const link of $('pin-list').querySelectorAll('.pin-link')) {
    if (isCurrentPin(link.dataset)) link.setAttribute('aria-current', 'location');
    else link.removeAttribute('aria-current');
  }
}

function setPinsExpanded(expanded) {
  $('pins-toggle').setAttribute('aria-expanded', String(expanded));
  $('pin-list').inert = !expanded;
}

$('pins-toggle').onclick = () => setPinsExpanded($('pin-list').inert);

function renderPins() {
  const list = $('pin-list');
  const rows = folderPins.flatMap(pin => {
    const profile = model.profiles.find(item => item.id === pin.id);
    if (!profile) return [];

    const row = element('div', 'pin-row');
    const address = 's3://' + pin.bucket + '/' + pin.prefix;
    const prefix = pin.prefix.replace(/\/+$/, '');
    const separator = prefix.lastIndexOf('/');
    const name = prefix.slice(separator + 1) || pin.bucket;
    const context = prefix ? pin.bucket + (separator > 0 ? '/' + prefix.slice(0, separator) : '') : profile.name;
    const link = button('', 'pin-link', () => {
      if (profile.bucket && profile.bucket !== pin.bucket) {
        notify('This connection is scoped to a different bucket.');
        return;
      }
      if (profile !== model.profile) selectProfile(profile);
      navigate(pin.bucket, pin.prefix);
    });

    link.dataset.id = pin.id;
    link.dataset.bucket = pin.bucket;
    link.dataset.prefix = pin.prefix;
    link.title = profile.name + ' · ' + address;
    const glyph = element('span', 'pin-icon');
    glyph.append(icon('folder'));
    const text = element('span', 'pin-text');
    text.append(element('span', 'pin-name truncate', name), element('span', 'pin-context truncate', context));
    link.append(glyph, text);

    const remove = iconButton('Unpin ' + address, 'x', () => {
      const index = [...list.children].indexOf(row);
      folderPins = folderPins.filter(item => item !== pin);
      storePins();
      const links = [...list.querySelectorAll('.pin-link')];
      (links[Math.min(index, links.length - 1)] || $('add')).focus();
    });
    remove.classList.add('pin-remove');
    row.append(link, remove);
    return [row];
  });
  $('pins').hidden = !rows.length;
  if (!rows.length) setPinsExpanded(false);
  list.replaceChildren(...rows);
  updatePinSelection();
}

$('pin-folder').onclick = () => {
  if (!model.bucket) return;
  const existing = folderPins.find(isCurrentPin);
  if (existing) folderPins = folderPins.filter(pin => pin !== existing);
  else folderPins.push({id: model.profile.id, bucket: model.bucket, prefix: model.prefix});
  storePins();
};

function shareDownloadLink(entry) {
  const location = target(entry.key);
  const form = element('form', 'workspace-form');
  const duration = element('select');
  for (const [seconds, label] of [[900, '15 minutes'], [3600, '1 hour'], [86400, '24 hours']]) {
    const option = element('option', '', label);
    option.value = seconds;
    duration.append(option);
  }
  duration.value = '3600';
  const status = dialogStatus();
  const link = element('input');
  link.readOnly = true;
  const urlField = dialogField('Download URL', link);
  urlField.hidden = true;
  const copy = button('Copy link', 'button secondary', async () => {
    try {
      await navigator.clipboard.writeText(link.value);
      notify('Download link copied.');
    } catch { link.select(); }
  }, 'copy');
  copy.hidden = true;
  const generate = formAction('Create link');
  duration.onchange = () => { urlField.hidden = true; copy.hidden = true; status.textContent = ''; };
  form.append(dialogField('Link duration', duration), status, generate, urlField, copy);
  form.onsubmit = async event => {
    event.preventDefault();
    generate.disabled = true;
    duration.disabled = true;
    urlField.hidden = true;
    copy.hidden = true;
    status.textContent = 'Creating link…';
    try {
      const result = await api('/api/download-link', location, {
        method: 'POST', body: JSON.stringify(Number(duration.value)),
      });
      link.value = result.url;
      urlField.hidden = false;
      copy.hidden = false;
      status.textContent = 'Expires ' + new Date(result.expires).toLocaleString();
    } catch (error) { status.textContent = error.message; }
    finally { generate.disabled = false; duration.disabled = false; }
  };
  showWorkspaceDialog('Temporary download link', form);
}

function folderPath(value) {
  const match = /^s3:\/\/([A-Za-z0-9._-]+)(?:\/(.*))?$/.exec(value.trim());
  if (!match || ['.', '..'].includes(match[1])) throw new Error('Enter a folder path beginning with s3://.');
  const prefix = match[2] ? match[2].replace(/\/?$/, '/') : '';
  if (new TextEncoder().encode(prefix).length > 1024 || prefix.split('/').some(part => part === '.' || part === '..')) {
    throw new Error('Enter a valid S3 folder prefix.');
  }
  return {bucket: match[1], prefix};
}

function showWorkspaceDialog(title, body) {
  $('workspace-title').textContent = title;
  workspaceContent.replaceChildren(body);
  workspaceDialog.showModal();
}

function dialogField(label, input) {
  const field = element('label', 'workspace-field', label);
  field.append(input);
  return field;
}

function formAction(label) {
  const submit = element('button', 'button primary', label);
  submit.type = 'submit';
  return submit;
}

function dialogStatus() {
  const status = element('p', 'muted');
  status.setAttribute('role', 'status');
  return status;
}

function folderInput(current) {
  const input = element('input');
  input.required = true;
  input.placeholder = 's3://bucket/folder/';
  input.value = current;
  const options = element('datalist');
  options.id = 'workspace-pins';
  for (const pin of folderPins.filter(pin => pin.id === model.profile.id)) {
    const option = element('option');
    option.value = 's3://' + pin.bucket + '/' + pin.prefix;
    options.append(option);
  }
  if (options.childElementCount) input.setAttribute('list', options.id);
  return {input, options};
}

$('go-path').onclick = () => {
  const form = element('form', 'workspace-form');
  const {input, options} = folderInput(model.bucket ? 's3://' + model.bucket + '/' + model.prefix : '');
  const status = dialogStatus();
  form.append(dialogField('Folder path', input), options, status, formAction('Go to folder'));
  form.onsubmit = event => {
    event.preventDefault();
    try {
      const path = folderPath(input.value);
      if (model.profile.bucket && path.bucket !== model.profile.bucket) throw new Error('This connection is scoped to ' + model.profile.bucket + '.');
      workspaceDialog.close();
      navigate(path.bucket, path.prefix);
    } catch (error) { status.textContent = error.message; }
  };
  showWorkspaceDialog('Go to S3 path', form);
  input.focus();
  input.select();
};

$('relocate-selection').onclick = () => relocateEntries(checkedEntries());

function relocateEntries(entries) {
  if (!entries.length || !model.bucket) return;
  const source = target(model.prefix);
  const form = element('form', 'workspace-form');
  const {input, options} = folderInput('s3://' + model.bucket + '/' + model.prefix);
  const operation = element('select');
  const policy = element('select');
  for (const [select, choices] of [[operation, [['copy', 'Copy'], ['move', 'Move']]],
    [policy, [['skip', 'Skip existing objects'], ['replace', 'Replace existing objects'], ['keep_both', 'Keep both']]]]) {
    for (const [value, label] of choices) {
      const option = element('option', '', label);
      option.value = value;
      select.append(option);
    }
  }
  const status = dialogStatus();
  const submit = formAction('Copy items');
  operation.onchange = () => { submit.textContent = operation.value === 'move' ? 'Move items' : 'Copy items'; };
  form.append(element('p', 'muted', entries.length === 1 ? name(entries[0]) : entries.length + ' selected items'),
    dialogField('Destination folder', input), options, dialogField('Operation', operation), dialogField('If a name already exists', policy), status, submit);
  form.onsubmit = async event => {
    event.preventDefault();
    submit.disabled = true;
    try {
      const destination = folderPath(input.value);
      if (destination.bucket !== source.bucket) throw new Error('Choose a destination in the same bucket.');
      status.textContent = 'Working…';
      const report = await api('/api/relocate', source, {method: 'POST', body: JSON.stringify({
        entries, destination, moving: operation.value === 'move', conflict: policy.value,
      })});
      status.textContent = report.completed + ' completed · ' + report.skipped + ' skipped' +
        (report.errors.length ? ' · ' + report.errors.length + ' failed' : '');
      submit.disabled = true;
      if (report.errors.length) {
        const errors = element('ul', 'workspace-results');
        errors.append(...report.errors.map(error => element('li', '', error)));
        form.append(errors);
      }
      if (model.profile?.id === source.id && model.bucket === source.bucket) loadItems(false, true);
    } catch (error) {
      status.textContent = error.message;
      submit.disabled = false;
    }
  };
  showWorkspaceDialog('Copy or move items', form);
  input.focus();
}

function inspectObject(entry) {
  const query = target(entry.key);
  const body = element('div', 'workspace-form');
  const controller = new AbortController();
  const signal = controller.signal;
  for (const [title, route] of [['Metadata', '/api/metadata'], ['Tags', '/api/tags']]) {
    const section = element('section', 'object-info-section');
    const content = element('dl', 'object-info-values');
    section.append(element('h3', '', title), content);
    content.textContent = 'Loading…';
    api(route, query, {signal}).then(value => {
      content.replaceChildren();
      const fields = Object.entries(value.headers || value);
      if (!fields.length) content.textContent = 'None';
      for (const [key, value] of fields) detailsPair(content, key, value);
    }).catch(error => { if (!signal.aborted) content.textContent = error.message; });
    body.append(section);
  }
  const versions = element('section', 'object-info-section');
  const rows = element('ul', 'workspace-results');
  const status = dialogStatus();
  let next;
  const more = button('Load more versions', 'button secondary', () => loadVersions());
  more.hidden = true;
  async function loadVersions() {
    more.hidden = true;
    status.textContent = 'Loading versions…';
    try {
      const page = await api('/api/versions', {...query, marker: next?.key, cursor: next?.version}, {signal});
      next = page.next;
      for (const version of page.items) {
        const row = element('li', 'version-row');
        const label = version.Deleted ? 'Delete marker' : version.IsLatest ? 'Current version' : 'Previous version';
        row.append(element('strong', '', label), element('small', 'muted', version.LastModified + ' · ' + version.VersionId));
        if (!version.Deleted) {
          const download = element('a', 'button outline', 'Download version');
          download.href = url('/api/download', {...query, version: version.VersionId});
          download.download = name(entry);
          row.append(download);
        }
        rows.append(row);
      }
      more.hidden = !next;
      status.textContent = rows.childElementCount ? '' : 'No versions returned.';
    } catch (error) { if (!signal.aborted) status.textContent = error.message; }
  }
  versions.append(element('h3', '', 'Versions'), status, rows, more);
  body.append(versions);
  showWorkspaceDialog(name(entry), body);
  workspaceDialog.addEventListener('close', () => controller.abort(), {once: true});
  loadVersions();
}

let noticeTimer;
function notify(message) {
  clearTimeout(noticeTimer);
  $('notice').textContent = message;
  $('notice').hidden = false;
  noticeTimer = setTimeout(() => { $('notice').hidden = true; }, 5000);
}

const collator = new Intl.Collator(undefined, {numeric: true, sensitivity: 'base'});
const dateFormat = new Intl.DateTimeFormat(undefined, {year: 'numeric', month: 'short', day: 'numeric'});
const countFormat = new Intl.NumberFormat();

function name(entry) {
  const key = entry.kind === 'prefix' ? entry.key.slice(0, -1) : entry.key;
  return key.split('/').pop() || entry.key;
}

function ext(filename) { return filename.includes('.') ? filename.split('.').pop().toLowerCase() : ''; }

function bytes(size) {
  if (size < 1024) return size + ' B';
  const exponent = Math.min(4, Math.floor(Math.log(size) / Math.log(1024)));
  return (size / (1024 ** exponent)).toFixed(1) + ' ' + ['B', 'KiB', 'MiB', 'GiB', 'TiB'][exponent];
}

function date(value) {
  const time = Date.parse(value);
  return Number.isNaN(time) ? '—' : dateFormat.format(time);
}

const imageTypes = ['png', 'jpg', 'jpeg', 'webp', 'gif', 'avif', 'bmp', 'ico'];

function descriptor(entry) {
  if (entry.kind === 'bucket') return ['Bucket', 'database'];
  if (entry.kind === 'prefix') return ['Folder', 'folder'];
  const extension = ext(name(entry));
  if (imageTypes.includes(extension)) return ['Image', 'image'];
  if (extension === 'pdf') return ['PDF', 'file-text'];
  if (['csv', 'tsv', 'xlsx', 'xlsm'].includes(extension)) return ['Spreadsheet', 'file-text'];
  if (['zip', 'gz', 'tar', 'rar', '7z'].includes(extension)) return ['Archive', 'archive'];
  return ['Document', 'file-text'];
}

function marker(glyph, large = false) {
  const node = element('span', (large ? 'detail-marker ' : 'object-marker ') + glyph);
  node.append(icon(glyph));
  return node;
}

function target(key, location = model) {
  return {id: location.profile.id, bucket: location.bucket, key};
}

function selectedEntry() {
  return model.selected && model.entries.find(entry => entry.kind === model.selected.kind && entry.key === model.selected.key);
}

function checkedEntries() {
  return model.entries.filter(entry => entry.kind === 'object' && model.checked.has(entry.key));
}

function visibleEntries() {
  const entries = model.entries.filter(entry => name(entry).toLowerCase().includes(model.filtering));
  const direction = model.ascending ? 1 : -1;
  return entries.sort((a, b) => {
    const group = Number(a.kind === 'object') - Number(b.kind === 'object');
    if (group) return group;
    const value = model.sort === 'size' ? a.size - b.size :
      model.sort === 'modified' ? collator.compare(a.modified, b.modified) :
      model.sort === 'kind' ? collator.compare(descriptor(a)[0], descriptor(b)[0]) : 0;
    return direction * (value || collator.compare(name(a), name(b)));
  });
}

function pathOf(entry) {
  return entry.kind === 'bucket' ? 's3://' + entry.key : 's3://' + model.bucket + '/' + entry.key;
}

function renderConnections() {
  $('connections').replaceChildren(...model.profiles.map(profile => {
    const row = element('div', 'connection');
    const activate = button('', 'connection-name', () => selectProfile(profile), 'database');
    activate.append(element('span', '', profile.name));
    if (model.profile?.id === profile.id) activate.setAttribute('aria-current', 'true');
    activate.title = profile.managed ? profile.name + ' · Configured by the environment' : profile.name;
    row.append(activate);
    if (!profile.managed) row.append(iconButton('Edit ' + profile.name, 'folder-connection', () => openConnection(profile)));
    return row;
  }));
}

function headingName() {
  return model.prefix ? model.prefix.slice(0, -1).split('/').pop() || '/' : model.bucket || 'Buckets';
}

function renderLocation() {
  const active = Boolean(model.profile);
  $('heading').hidden = !active;
  $('upload').hidden = !model.bucket;
  $('upload-folder').hidden = !model.bucket || !('webkitdirectory' in $('upload-folder-input'));
  $('upload').disabled = !model.bucket;
  $('new-folder').hidden = !model.bucket;
  $('new-folder').disabled = model.loading;
  $('filter').disabled = !active;
  $('back').disabled = !model.history.length || model.loading;
  $('up').disabled = !model.bucket || (!model.prefix && Boolean(model.profile?.bucket)) || model.loading;
  $('refresh').disabled = !active || model.loading;
  $('go-path').disabled = !active;
  $('pin-folder').hidden = !model.bucket;
  const pinned = folderPins.some(isCurrentPin);
  updatePinSelection();
  $('pin-folder').classList.toggle('selected', pinned);
  $('pin-folder').setAttribute('aria-pressed', String(pinned));
  $('pin-folder').setAttribute('aria-label', pinned ? 'Unpin folder' : 'Pin folder');
  $('pin-folder').title = pinned ? 'Unpin folder' : 'Pin folder';
  $('location').textContent = active ? headingName() : '';
  $('endpoint-status').hidden = !active;
  const crumbs = breadcrumbs;
  crumbs.replaceChildren();
  if (!active) return;

  if (!model.profile.bucket) crumbs.append(button('Buckets', 'crumb', () => navigate('', '')));
  if (model.bucket) {
    if (crumbs.childNodes.length) crumbs.append(icon('chevron-right'));
    crumbs.append(button(model.bucket, 'crumb', () => navigate(model.bucket, '')));
  }
  let prefix = '';
  for (const segment of model.prefix.split('/').slice(0, -1)) {
    prefix += segment + '/';
    const current = prefix;
    crumbs.append(icon('chevron-right'), button(segment || '/', 'crumb', () => navigate(model.bucket, current)));
  }
  crumbs.lastElementChild?.setAttribute('aria-current', 'location');
  showCurrentCrumb();
}

function emptyState(glyph, title, detail, action) {
  const node = element('div', 'empty');
  node.append(marker(glyph, true), element('h2', '', title));
  if (detail) node.append(element('p', '', detail));
  if (action) node.append(action);
  return node;
}

const listing = $('listing-content');
const listingObserver = new IntersectionObserver(records => {
  if (records.some(record => record.isIntersecting && record.target.isConnected)
      && !model.loading && model.cursor && !model.filtering) loadItems(true);
}, {root: listing, rootMargin: '0px 0px 160px'});
let tableWindow;
let listedEntries = [];
const tableRowHeight = 43;
const tableOverscan = 12;

listing.addEventListener('scroll', () => renderTableWindow());
new ResizeObserver(() => renderTableWindow()).observe(listing);

let listingRows = [];
let selectAll;
function renderListing() {
  const content = listing;
  const scrollTop = content.scrollTop;
  listingObserver.disconnect();
  tableWindow = null;
  content.replaceChildren();
  listingRows = [];
  selectAll = null;
  const entries = visibleEntries();
  listedEntries = entries;
  if (!model.profile) {
    content.append(emptyState('database', 'Connect to S3', 'Add an AWS S3 or S3-compatible connection to browse and transfer files.',
      button('Add connection', 'button primary', () => openConnection(), 'plus')));
  } else if (model.loading && !model.entries.length) {
    content.append(emptyState('folder', 'Loading items…'));
  } else if (model.error && !model.entries.length) {
    content.append(emptyState('circle-alert', 'Couldn’t load items', model.error,
      button('Retry', 'button secondary', () => loadItems())));
  } else if (!entries.length) {
    content.append(emptyState('folder', model.filtering ? 'No matching items' : model.bucket ? 'This location is empty' : 'No buckets found',
      model.filtering ? 'Try another filter.' : model.bucket ? 'Upload files to add objects here.' : ''));
  } else {
    content.append(model.grid ? renderGrid(entries) : renderTable(entries));
  }
  if (model.cursor && !model.error) {
    const more = button(model.loading ? 'Loading…' : 'Load more', 'button secondary load-more', () => loadItems(true));
    more.disabled = model.loading;
    content.append(more);
    if (!model.loading && !model.filtering) listingObserver.observe(more);
  }
  if (model.error && model.entries.length) content.append(emptyState('circle-alert', 'Couldn’t load more items', model.error, button('Retry', 'button secondary', () => loadItems(Boolean(model.cursor)))));
  renderTableWindow(scrollTop);
  content.scrollTop = scrollTop;
  updateSelection();
}

function selectionBox(label, change) {
  const box = element('input');
  box.type = 'checkbox';
  box.setAttribute('aria-label', label);
  box.addEventListener('keydown', event => event.stopPropagation());
  box.addEventListener('click', event => event.stopPropagation());
  box.addEventListener('change', () => { change(box.checked); updateSelection(); });
  return box;
}

function visibleSelection() {
  selectAll = selectionBox('Select all visible files', checked => {
    for (const entry of listedEntries) {
      if (entry.kind === 'object') setChecked(entry.key, checked);
    }
  });
  return selectAll;
}

function setChecked(key, checked) {
  if (checked) model.checked.add(key);
  else model.checked.delete(key);
}

function bindEntry(row, entry) {
  row.tabIndex = 0;
  row.addEventListener('click', () => { model.selected = entry; updateSelection(); });
  row.addEventListener('dblclick', () => openEntry(entry));
  row.addEventListener('keydown', event => {
    if ((event.key === 'Enter' || (event.key === ' ' && entry.kind === 'object')) && event.target === row) {
      event.preventDefault();
      model.selected = entry;
      updateSelection();
      openEntry(entry);
    }
  });
  const box = entry.kind === 'object' ? selectionBox('Select ' + name(entry), checked => setChecked(entry.key, checked)) : null;
  box?.addEventListener('dblclick', event => event.stopPropagation());
  listingRows.push({row, entry, box});
  return box;
}

function entryName(entry) {
  const filename = element('span', 'truncate', name(entry));
  filename.title = name(entry);
  return filename;
}

function objectActions(entry) {
  const actions = element('div', 'object-actions');
  actions.addEventListener('click', event => event.stopPropagation());
  actions.addEventListener('dblclick', event => event.stopPropagation());
  const rename = iconButton('Rename ' + name(entry), 'file-rename', () => openNameDialog(entry));
  rename.disabled = model.loading || (entry.kind === 'object' && entry.key.endsWith('/'));
  const download = iconButton('Download ' + name(entry), 'arrow-down-to-line', () => startDownload([entry]));
  const remove = iconButton('Delete ' + name(entry), 'trash', () => openDeleteDialog([entry]));
  remove.classList.add('delete-file');
  actions.append(rename, download, remove);
  return actions;
}

function renderTable(entries) {
  const table = element('table', 'object-table');
  const head = table.createTHead().insertRow();
  if (model.bucket) {
    table.classList.add('has-checks');
    const cell = element('th', 'check-cell');
    cell.append(visibleSelection());
    head.append(cell);
  }
  for (const [field, label] of [['name','Name'], ['kind','Kind'], ['size','Size'], ['modified','Modified']]) {
    const cell = element('th', 'column-' + field);
    cell.scope = 'col';
    const current = model.sort === field;
    if (current) cell.setAttribute('aria-sort', model.ascending ? 'ascending' : 'descending');
    const sort = button(label, 'sort-button', () => {
      model.ascending = model.sort !== field || !model.ascending;
      model.sort = field;
      renderListing();
      $('listing-content').querySelector('.column-' + field + ' button')?.focus();
    });
    if (current) sort.append(icon(model.ascending ? 'arrow-up' : 'arrow-down'));
    cell.append(sort);
    head.append(cell);
  }
  if (model.bucket) {
    const cell = element('th', 'column-actions', 'Actions');
    cell.scope = 'col';
    head.append(cell);
  }
  table.setAttribute('aria-rowcount', String(entries.length + 1));
  tableWindow = {body: table.createTBody(), entries, start: -1, end: -1};
  return table;
}

function renderTableWindow(scrollTop = listing.scrollTop) {
  if (!tableWindow) return;
  const {body, entries} = tableWindow;
  const start = Math.min(entries.length - 1, Math.max(0, Math.floor(scrollTop / tableRowHeight) - tableOverscan));
  const end = Math.min(entries.length, start + Math.ceil(listing.clientHeight / tableRowHeight) + tableOverscan * 2);
  if (start === tableWindow.start && end === tableWindow.end) return;
  tableWindow.start = start;
  tableWindow.end = end;
  listingRows = [];
  body.replaceChildren();
  addTableSpacer(body, start);
  for (let index = start; index < end; index++) {
    const entry = entries[index];
    const row = body.insertRow();
    row.setAttribute('aria-rowindex', String(index + 2));
    const box = bindEntry(row, entry);
    if (model.bucket) {
      const cell = row.insertCell();
      cell.className = 'check-cell';
      if (box) cell.append(box);
    }
    const [kind, glyph] = descriptor(entry);
    const label = element('div', 'object-name');
    label.append(marker(glyph), entryName(entry));
    const cell = row.insertCell();
    cell.className = 'column-name';
    cell.append(label);
    for (const [field, value] of [['kind', kind], ['size', entry.kind === 'object' ? bytes(entry.size) : '—'],
      ['modified', date(entry.modified)]]) {
      const cell = row.insertCell();
      cell.className = 'column-' + field + ' muted';
      cell.textContent = value;
    }
    if (model.bucket) {
      const actions = row.insertCell();
      actions.className = 'column-actions';
      if (entry.kind !== 'bucket') actions.append(objectActions(entry));
    }
  }
  addTableSpacer(body, entries.length - end);
  updateRowHighlights(selectedEntry());
}

function addTableSpacer(body, rows) {
  if (!rows) return;
  const row = body.insertRow();
  row.className = 'table-spacer';
  row.setAttribute('aria-hidden', 'true');
  const cell = row.insertCell();
  cell.colSpan = model.bucket ? 6 : 4;
  cell.style.height = rows * tableRowHeight + 'px';
}

function renderGrid(entries) {
  const content = element('div');
  if (model.bucket) {
    const controls = element('label', 'grid-selection');
    controls.append(visibleSelection(), document.createTextNode('Select visible files'));
    content.append(controls);
  }
  const grid = element('ul', model.bucket ? 'object-grid has-actions' : 'object-grid');
  for (const entry of entries) {
    const card = element('li', 'object-card');
    const box = bindEntry(card, entry);
    if (box) card.append(box);
    card.append(marker(descriptor(entry)[1]), entryName(entry));
    if (entry.kind !== 'bucket') card.append(objectActions(entry));
    grid.append(card);
  }
  content.append(grid);
  return content;
}

function setViewMode(grid) {
  model.grid = grid;
  for (const [id, active] of [['list-view', !grid], ['grid-view', grid]]) {
    $(id).classList.toggle('selected', active);
    $(id).setAttribute('aria-pressed', String(active));
  }
  $('listing-content').scrollTop = 0;
  renderListing();
}

$('sidebar-toggle').onclick = event => {
  const sidebar = $('connections-sidebar');
  const collapsed = sidebar.closest('.workspace').classList.toggle('sidebar-hidden');
  sidebar.inert = collapsed;
  event.currentTarget.setAttribute('aria-expanded', String(!collapsed));
};
$('list-view').onclick = () => setViewMode(false);
$('grid-view').onclick = () => setViewMode(true);

function updateRowHighlights(selected) {
  for (const {row, entry, box} of listingRows) {
    const checked = Boolean(box && model.checked.has(entry.key));
    if (box) box.checked = checked;
    const active = selected === entry || (selected?.key === entry.key && selected?.kind === entry.kind);
    if (model.grid) row.dataset.selected = String(active || checked);
    else row.setAttribute('aria-selected', String(active || checked));
  }
}

function updateSelection() {
  const selected = selectedEntry();
  updateRowHighlights(selected);
  if (selectAll) {
    const keys = listedEntries.filter(entry => entry.kind === 'object').map(entry => entry.key);
    const marked = keys.filter(key => model.checked.has(key)).length;
    selectAll.disabled = !keys.length;
    selectAll.checked = keys.length > 0 && marked === keys.length;
    selectAll.indeterminate = marked > 0 && marked < keys.length;
  }
  const count = model.checked.size;
  $('download').hidden = count < 2;
  $('delete').hidden = count < 2;
  $('relocate-selection').hidden = count < 2;
  $('relocate-selection').disabled = model.loading;
  $('download').disabled = model.loading;
  $('delete').disabled = model.loading;
  $('download').lastChild.textContent = `Download (${count})`;
  $('delete').lastChild.textContent = `Delete (${count})`;
  const subtitle = $('subtitle');
  if (model.checked.size) {
    if (!subtitle.querySelector('button')) {
      subtitle.replaceChildren(element('span', 'selected-count'), button('Clear', 'button clear-selection', () => {
        model.checked.clear();
        updateSelection();
        $('new-folder').focus();
      }));
    }
    subtitle.firstChild.textContent = model.checked.size + ' selected';
  } else {
    subtitle.textContent = model.profile ? model.profile.name + ' · ' + model.profile.region : '';
  }
  const total = listedEntries.length;
  const countText = total === model.entries.length ? total + (total === 1 ? ' item' : ' items') :
    total + ' of ' + model.entries.length + ' items';
  $('status').textContent = model.loading ? 'Loading…' : model.profile ?
    countText + (model.cursor ? ' loaded' : '') : 'Ready';
  renderDetails(selected);
}

function detailsPair(list, label, value) {
  const valueNode = element('dd', '', value);
  list.append(element('dt', '', label), valueNode);
}

function renderDetails(entry) {
  const panel = $('details');
  panel.hidden = !model.details || !model.profile;
  $('inspect').setAttribute('aria-pressed', String(model.details));
  $('inspect').classList.toggle('selected', model.details);
  if (panel.hidden) return;
  const header = element('div', 'details-header');
  header.append(element('h2', '', 'Details'), iconButton('Hide details', 'x', toggleDetails));
  const body = element('div', 'details-body');
  const item = entry || {key: model.prefix || model.bucket || 'Buckets', kind: model.prefix ? 'prefix' : 'bucket'};
  const [kind, glyph] = descriptor(item);
  const title = element('h3', 'truncate', name(item));
  title.title = name(item);
  body.append(marker(glyph, true), title, element('p', 'detail-kind muted', kind));
  const data = element('div', 'detail-data');
  if (entry || model.bucket) {
    const path = pathOf(item);
    const pathDetails = element('div', 'path-details');
    const pathHeader = element('div', 'path-header');
    const copy = button('Copy path', 'button detail-copy', async () => {
      try {
        await navigator.clipboard.writeText(path);
        copy.replaceChildren(icon('circle-check'), document.createTextNode('Copied'));
        setTimeout(() => copy.replaceChildren(icon('copy'), document.createTextNode('Copy path')), 1800);
      } catch {
        notify('Select the S3 path to copy it.');
      }
    }, 'copy');
    pathHeader.append(element('strong', 'muted', 'S3 path'), copy);
    pathDetails.append(pathHeader, element('p', 'path-value', path));
    data.append(pathDetails);
  }
  if (item.kind === 'object') {
    data.append(button('Preview file', 'button secondary detail-preview', () => openPreview(item), 'eye'));
    const metadata = element('dl', 'detail-metadata');
    detailsPair(metadata, 'Size', bytes(item.size));
    detailsPair(metadata, 'Modified', date(item.modified));
    data.append(button('Copy temporary link', 'button detail-preview outline', () => shareDownloadLink(item), 'copy'));
    data.append(metadata, button('Metadata and versions', 'button detail-preview outline', () => inspectObject(item)));
  }
  if (entry?.kind === 'prefix') {
    data.append(button('Download folder', 'button detail-preview outline', () => startDownload([entry]), 'arrow-down-to-line'));
  }
  if (entry && entry.kind !== 'bucket') {
    data.append(button('Copy / move', 'button detail-preview outline', () => relocateEntries([entry]), 'copy'));
  }
  if (!entry) data.append(element('p', 'muted', 'Select an item to see its details.'));
  body.append(data);
  panel.replaceChildren(header, body);
}

function toggleDetails() {
  model.details = !model.details;
  renderDetails(selectedEntry());
}

function resetListing() {
  model.entries = [];
  model.cursor = null;
  model.selected = null;
  model.checked.clear();
  model.filtering = '';
  $('filter').value = '';
  listing.scrollTop = 0;
}

async function loadItems(append = false, preserve = false) {
  if (append && (model.loading || !model.cursor)) return;
  const ticket = ++model.generation;
  if (!model.profile) {
    model.loading = false;
    renderLocation();
    renderListing();
    return;
  }
  const cursor = append ? model.cursor : undefined;
  if (append && !cursor) return;
  if (!append && !preserve) resetListing();
  if (!append) { model.cursor = null; model.listedCursors.clear(); }
  model.loading = true;
  model.error = '';
  renderLocation();
  renderListing();
  try {
    const page = await api('/api/list', {...target(model.prefix), cursor});
    if (ticket !== model.generation) return;
    if (page.next && model.listedCursors.has(page.next)) {
      model.cursor = null;
      throw new Error('The endpoint repeated a listing cursor. Refresh the folder to try again.');
    }
    if (page.next) model.listedCursors.add(page.next);
    model.entries = append ? model.entries.concat(page.entries) : page.entries;
    model.cursor = page.next;
    const keys = new Set(model.entries.map(entry => entry.key));
    for (const key of model.checked) if (!keys.has(key)) model.checked.delete(key);
  } catch (error) {
    if (ticket === model.generation) model.error = error.message;
  } finally {
    if (ticket === model.generation) {
      model.loading = false;
      renderLocation();
      renderListing();
    }
  }
}

function selectProfile(profile, force = false) {
  if (!force && model.profile?.id === profile.id) return;
  model.profile = profile;
  model.bucket = profile?.bucket || '';
  model.prefix = '';
  model.history = [];
  resetListing();
  renderConnections();
  loadItems();
}

function navigate(bucket, prefix) {
  if (model.bucket === bucket && model.prefix === prefix) return;
  model.history.push({bucket: model.bucket, prefix: model.prefix});
  model.bucket = bucket;
  model.prefix = prefix;
  loadItems();
}

function openEntry(entry) {
  if (entry.kind === 'bucket') navigate(entry.key, '');
  else if (entry.kind === 'prefix') navigate(model.bucket, entry.key);
  else openPreview(entry);
}

$('back').onclick = () => {
  const last = model.history.pop();
  if (last) {
    model.bucket = last.bucket;
    model.prefix = last.prefix;
    loadItems();
  }
};
$('up').onclick = () => {
  if (model.prefix) navigate(model.bucket, model.prefix.slice(0, -1).split('/').slice(0, -1).map(segment => segment + '/').join(''));
  else if (!model.profile?.bucket) navigate('', '');
};
$('refresh').onclick = () => loadItems(false, true);
$('inspect').onclick = toggleDetails;
$('filter').oninput = event => {
  model.filtering = event.target.value.toLowerCase().trim();
  model.checked.clear();
  $('listing-content').scrollTop = 0;
  renderListing();
};
$('add').onclick = () => openConnection();

const connectionForm = $('connection-form');
let editing = null;

async function openConnection(profile) {
  editing = profile || null;
  connectionForm.reset();
  $('connection-title').textContent = profile ? 'Edit connection' : 'Add connection';
  $('connection-error').hidden = true;
  $('remove-connection').hidden = !profile;
  $('connection-status').hidden = true;
  $('test-connection').disabled = Boolean(profile);
  connectionForm.elements.secret.required = !profile;
  connectionForm.elements.secret.placeholder = profile ? 'Leave blank to keep current secret' : '';
  connectionForm.elements.token.placeholder = profile ? 'Leave blank to keep current token' : '';
  $('save-connection').disabled = Boolean(profile);
  $('connection-dialog').showModal();
  if (!profile) return;
  try {
    const value = await api('/api/connection', {id: profile.id});
    if (editing !== profile || !$('connection-dialog').open) return;
    for (const field of ['name', 'endpoint', 'region', 'bucket', 'access_key']) connectionForm.elements[field].value = value[field];
    connectionForm.elements.path_style.checked = value.path_style;
    $('save-connection').disabled = false;
    $('test-connection').disabled = false;
  } catch (error) {
    formError(error.message);
  }
}

function formError(message) {
  $('connection-error').textContent = message;
  $('connection-error').hidden = false;
}

function connectionValues() {
  const values = Object.fromEntries(new FormData(connectionForm));
  values.path_style = connectionForm.elements.path_style.checked;
  if (editing) {
    values.id = editing.id;
    if (!values.secret) delete values.secret;
    if (!values.token) delete values.token;
  }
  return values;
}

$('test-connection').onclick = async () => {
  if (!connectionForm.reportValidity()) return;
  const values = connectionValues();
  const status = $('connection-status');
  const controls = [...connectionForm.elements].filter(control => !control.disabled);
  for (const control of controls) control.disabled = true;
  $('connection-error').hidden = true;
  status.hidden = false;
  status.textContent = 'Testing connection…';
  try {
    const result = await api('/api/connections/test', null, {method: 'POST', body: JSON.stringify(values)});
    status.textContent = result.message;
  } catch (error) {
    status.hidden = true;
    formError(error.message);
  } finally {
    for (const control of controls) control.disabled = false;
  }
};
connectionForm.addEventListener('input', () => { $('connection-status').hidden = true; });

connectionForm.onsubmit = async event => {
  event.preventDefault();
  const values = connectionValues();
  $('save-connection').disabled = true;
  $('test-connection').disabled = true;
  $('connection-status').hidden = true;
  $('connection-error').hidden = true;
  try {
    const profile = await api('/api/connections', null, {method: 'POST', body: JSON.stringify(values)});
    const index = model.profiles.findIndex(old => old.id === profile.id);
    if (index >= 0) model.profiles[index] = profile;
    else model.profiles.push(profile);
    renderPins();
    $('connection-dialog').close();
    selectProfile(profile, true);
  } catch (error) { formError(error.message); }
  finally { $('save-connection').disabled = false; $('test-connection').disabled = false; }
};

$('remove-connection').onclick = async () => {
  if (!editing) return;
  const profile = editing;
  if (!window.confirm('Remove the connection “' + profile.name + '” from S3UI?')) return;
  try {
    await api('/api/connection', {id: profile.id}, {method: 'DELETE'});
    model.profiles = model.profiles.filter(item => item.id !== profile.id);
    folderPins = folderPins.filter(item => item.id !== profile.id);
    storePins();
    $('connection-dialog').close();
    if (model.profile?.id === profile.id) selectProfile(model.profiles[0] || null, true);
    else renderConnections();
  } catch (error) { formError(error.message); }
};

function startDownload(entries) {
  if (!entries.length) return;
  if (entries.length === 1 && entries[0].kind === 'prefix') {
    const [folder] = entries;
    saveDownload({
      title: name(folder) + '.zip', location: pathOf(folder),
      selection: {id: model.profile.id, bucket: model.bucket, folder: folder.key},
      total: 0,
    });
    return;
  }
  const selection = {id: model.profile.id, bucket: model.bucket, keys: entries.map(entry => entry.key)};
  const title = entries.length === 1 ? name(entries[0]) : model.bucket + '-selection.zip';
  const location = entries.length === 1 ? pathOf(entries[0]) : entries.length + ' files · s3://' + model.bucket + '/' + model.prefix;
  saveDownload({
    title, location, selection,
    total: entries.reduce((sum, entry) => sum + entry.size, 0),
  });
}

async function saveDownload({title, location, selection, total}) {
  let destination;
  if (typeof window.showSaveFilePicker === 'function') {
    try {
      destination = await window.showSaveFilePicker({suggestedName: title});
    } catch (error) {
      if (error.name === 'AbortError') return;
      if (!['SecurityError', 'NotAllowedError', 'TypeError'].includes(error.name)) {
        notify('Could not open the save dialog.');
        return;
      }
    }
  }

  const item = {direction: 'download', title, location, selection, total, status: 'active',
    message: 'Preparing download…', progress: null};
  item.started = performance.now();
  model.transfers.push(item);
  model.transferOpen = true;
  scheduleTransfers();

  try {
    const {ticket} = await api('/api/download-selection', null, {method: 'POST', body: JSON.stringify(selection)});
    item.ticket = ticket;
    if (item.cancelRequested) {
      await cancelTransfer(item);
      item.status = 'canceled';
      item.message = 'Canceled';
      scheduleTransfers();
      return;
    }
    const href = url('/api/download-selection', {ticket});
    if (destination) {
      const writable = await destination.createWritable();
      const monitor = new AbortController();
      item.controller = new AbortController();
      watchSaveProgress(ticket, item, monitor.signal);
      try {
        const response = await fetch(href, {signal: item.controller.signal});
        if (!response.ok) throw new Error((await response.json()).error || 'The download stopped.');
        if (!selection.folder && selection.keys.length === 1) {
          await saveSingleObject(item, response, writable);
        } else {
          await response.body.pipeTo(writable, {signal: item.controller.signal});
        }
      } catch (error) {
        await writable.abort().catch(() => {});
        throw error;
      } finally {
        monitor.abort();
        item.controller = null;
      }
      item.status = 'done';
      item.message = 'Saved to ' + destination.name;
    } else {
      const link = element('a');
      link.href = href;
      link.download = title;
      document.body.append(link);
      link.click();
      link.remove();
      await watchBrowserDownload(ticket, item);
    }
  } catch (error) {
    item.status = item.cancelRequested ? 'canceled' : 'error';
    item.message = item.cancelRequested ? 'Canceled' : error.message || 'The download stopped.';
  }
  scheduleTransfers();
}

async function saveSingleObject(item, firstResponse, writable) {
  const etag = firstResponse.headers.get('etag');
  const length = firstResponse.headers.get('content-length');
  const total = length === null ? null : Number(length);
  const signal = item.controller.signal;
  let received = 0;
  let retries = 0;
  let response = firstResponse;
  for (;;) {
    const reader = response.body.getReader();
    let interrupted;
    try {
      for (;;) {
        let chunk;
        try { chunk = await reader.read(); }
        catch (error) { interrupted = error; break; }
        if (chunk.done) {
          if (total === null || received === total) {
            await writable.close();
            return;
          }
          interrupted = new Error('The object ended before the expected byte.');
          break;
        }
        await writable.write(chunk.value);
        received += chunk.value.byteLength;
        if (item.resuming && total) {
          item.progress = received / total;
          item.message = transferMetrics(item, received, total);
          scheduleTransfers();
        }
        if (total !== null && received > total) throw new Error('The object exceeded the expected size.');
      }
    } finally { reader.releaseLock(); }
    if (signal.aborted || !etag || !/^".*"$/.test(etag) ||
      total === null || !received || received >= total || retries++ === 2) throw interrupted;

    item.resuming = true;
    item.message = 'Resuming at ' + bytes(received) + '…';
    scheduleTransfers();
    const {id, bucket, keys: [key]} = item.selection;
    response = await fetch(url('/api/download', {id, bucket, key}), {
      signal, headers: {'Range': 'bytes=' + received + '-', 'If-Match': etag},
    });
    if (response.status !== 206 || response.headers.get('etag') !== etag ||
        response.headers.get('content-range') !== `bytes ${received}-${total - 1}/${total}`) {
      await response.body?.cancel();
      throw new Error('S3 could not resume the same object at the expected byte.');
    }
  }
}

function transferMetrics(item, moved, total) {
  const size = bytes(moved) + (total > 0 ? ' / ' + bytes(total) : '');
  const elapsed = (performance.now() - item.started) / 1000;
  if (elapsed < 0.5 || !moved || moved >= total) return size;
  const rate = moved / elapsed;
  const remaining = Math.ceil((total - moved) / rate);
  const eta = remaining >= 60 ? Math.floor(remaining / 60) + 'm ' + remaining % 60 + 's' : remaining + 's';
  return size + ' · ' + bytes(rate) + '/s · ' + eta + ' left';
}

async function cancelTransfer(item) {
  item.cancelRequested = true;
  if (item.status === 'queued') {
    item.status = 'canceled';
    item.message = 'Canceled';
  } else {
    item.message = 'Canceling…';
  }
  scheduleTransfers();
  try {
    if (item.ticket) await api('/api/cancel-transfer', {ticket: item.ticket}, {method: 'POST'});
    item.controller?.abort();
    item.request?.abort();
  } catch (error) {
    item.cancelRequested = false;
    notify(error.message);
  }
}

async function watchSaveProgress(ticket, item, signal) {
  while (!signal.aborted) {
    try {
      const transfer = await api('/api/download-progress', {ticket}, {signal});
      if (signal.aborted || item.resuming) return;
      item.progress = item.total > 0 ? Math.min(transfer.bytes / item.total, 1) : null;
      item.message = item.cancelRequested ? 'Canceling…' : transfer.status === 'done' ?
        'Finishing save…' : transferMetrics(item, transfer.bytes, item.total);
      scheduleTransfers();
    } catch {
      // The response stream reports failures and decides the final save status.
    }
    await new Promise(resolve => setTimeout(resolve, 600));
  }
}

async function watchBrowserDownload(ticket, item) {
  const started = Date.now();
  let misses = 0;
  while (item.status === 'active') {
    try {
      const transfer = await api('/api/download-progress', {ticket});
      misses = 0;
      if (transfer.status === 'pending') {
        item.message = 'Waiting for browser…';
        if (Date.now() - started > 12000) {
          item.status = 'error';
          item.message = 'The browser did not start the download. Check its download permissions or try again.';
        }
      } else {
        item.status = transfer.status;
        item.progress = item.total > 0 ? Math.min(transfer.bytes / item.total, 1) : null;
        if (transfer.status === 'done') item.message = 'Sent to browser · ' + bytes(transfer.bytes);
        else if (transfer.status === 'error') item.message = transfer.error || 'The download stopped.';
        else if (transfer.status === 'canceled') item.message = 'Canceled';
        else item.message = item.cancelRequested ? 'Canceling…' : transferMetrics(item, transfer.bytes, item.total);
      }
    } catch {
      if (++misses >= 20) {
        item.status = 'error';
        item.message = 'Could not track the download. Check your browser’s downloads.';
      }
    }
    scheduleTransfers();
    if (item.status === 'active') await new Promise(resolve => setTimeout(resolve, 600));
  }
}

$('download').onclick = () => {
  const entries = checkedEntries();
  if (entries.length > 1) startDownload(entries);
};

const nameDialog = $('name-dialog');
const nameForm = $('name-form');
const objectName = $('object-name');
const nameError = $('name-error');
let nameRequest;

function openNameDialog(entry) {
  if (!model.bucket || model.loading || nameDialog.open) return;
  const rename = Boolean(entry);
  const folder = entry?.kind === 'prefix';
  nameRequest = {
    rename, route: folder ? '/api/rename-folder' : rename ? '/api/rename' : '/api/folder',
    success: folder ? 'Folder renamed' : rename ? 'File renamed' : 'Folder created',
    location: target(entry?.key ?? model.prefix), prefix: model.prefix,
  };
  $('name-title').textContent = folder ? 'Rename folder' : rename ? 'Rename file' : 'New folder';
  $('name-label').textContent = rename && !folder ? 'File name' : 'Folder name';
  $('name-submit').textContent = rename ? 'Rename' : 'Create folder';
  objectName.value = entry ? name(entry) : '';
  nameError.hidden = true;
  nameDialog.showModal();
  objectName.focus();
  objectName.select();
}

$('new-folder').onclick = () => openNameDialog();
nameDialog.addEventListener('cancel', event => {
  if ($('name-submit').disabled) event.preventDefault();
});
nameForm.onsubmit = async event => {
  event.preventDefault();
  if ($('name-submit').disabled) return;
  const request = nameRequest;
  const value = objectName.value;
  const controls = nameForm.querySelectorAll('button, input');
  controls.forEach(control => { control.disabled = true; });
  nameError.hidden = true;
  const refresh = () => {
    if (model.profile?.id === request.location.id && model.bucket === request.location.bucket &&
        model.prefix === request.prefix) loadItems(false, true);
  };
  try {
    await api(request.route, request.location, {
      method: 'POST', body: JSON.stringify({name: value}),
    });
    nameDialog.close();
    notify(request.success);
    refresh();
  } catch (error) {
    nameError.textContent = error.message;
    nameError.hidden = false;
    if (request.rename) refresh();
  } finally {
    controls.forEach(control => { control.disabled = false; });
    if (nameDialog.open) objectName.focus();
  }
};

let deletion;
$('delete').onclick = () => {
  const entries = checkedEntries();
  if (entries.length > 1) openDeleteDialog(entries);
};

function openDeleteDialog(entries) {
  const dialog = $('delete-dialog');
  if (!entries.length || dialog.open || $('confirm-delete').disabled) return;
  if (entries.length > 100) { notify('Select up to 100 files to delete at once.'); return; }
  const count = entries.length;
  const folder = count === 1 && entries[0].kind === 'prefix';
  deletion = {location: target(folder ? entries[0].key : ''), keys: entries.map(entry => entry.key), folder};
  const action = folder ? 'Delete folder' : count === 1 ? 'Delete file' : 'Delete files';
  $('delete-title').textContent = count > 1 ? 'Delete ' + count + ' files?' : action + '?';
  $('delete-summary').textContent = (folder ?
    'This removes the folder and all objects in it, including subfolders.' :
    'This removes the selected files from S3.') + ' Recovery depends on the bucket’s versioning settings.';
  $('delete-path').textContent = count === 1 ? pathOf(entries[0]) : 's3://' + model.bucket + '/' + model.prefix;
  $('confirm-delete').textContent = action;
  dialog.showModal();
}

$('delete-dialog').addEventListener('cancel', event => {
  if ($('confirm-delete').disabled) event.preventDefault();
});
$('confirm-delete').onclick = async () => {
  const request = deletion;
  const dialog = $('delete-dialog');
  const controls = dialog.querySelectorAll('button');
  controls.forEach(control => { control.disabled = true; });
  try {
    if (request.folder) {
      const result = await api('/api/delete-folder', request.location, {method: 'POST'});
      if (result.failed) notify(result.deleted + ' objects deleted, ' + result.failed + ' failed. ' + result.first_error);
      else notify('Folder deleted');
    } else {
      const result = await api('/api/delete', request.location, {method: 'POST', body: JSON.stringify(request.keys)});
      if (result.failed.length) notify(result.failed.length + ' could not be deleted. ' + result.failed[0].error);
      else notify(result.deleted.length === 1 ? 'File deleted' : result.deleted.length + ' files deleted');
    }
  } catch (error) {
    notify(error.message);
  } finally {
    dialog.close();
    controls.forEach(control => { control.disabled = false; });
    if (model.profile?.id === request.location.id && model.bucket === request.location.bucket) loadItems(false, true);
  }
};

$('upload').onclick = () => $('upload-input').click();
$('upload-folder').onclick = () => $('upload-folder-input').click();
for (const input of [$('upload-input'), $('upload-folder-input')]) {
  input.onchange = event => {
    if (model.bucket) enqueueUploads([...event.target.files].map(file => ({
      file, relative: file.webkitRelativePath || file.name,
    })), target(''), model.prefix);
    event.target.value = '';
  };
}
$('listing-content').ondragover = event => {
  if (model.bucket && event.dataTransfer.types.includes('Files')) {
    event.preventDefault();
    event.dataTransfer.dropEffect = 'copy';
  }
};
$('listing-content').ondrop = async event => {
  if (!model.bucket) return;
  event.preventDefault();
  const destination = target('');
  const prefix = model.prefix;
  const items = [...event.dataTransfer.items].filter(item => item.kind === 'file');
  const files = [...event.dataTransfer.files];
  try {
    const roots = items.map(item => item.webkitGetAsEntry?.());
    const dropped = roots.length && roots.every(Boolean)
      ? (await Promise.all(roots.map(readDroppedEntry))).flat()
      : files.map(file => ({file, relative: file.name}));
    if (dropped.length) enqueueUploads(dropped, destination, prefix);
    else notify('No files found in the dropped folders.');
  } catch (error) { notify(error.message || 'Could not read the dropped files.'); }
};

async function readDroppedEntry(entry) {
  if (entry.isFile) {
    const file = await new Promise((resolve, reject) => entry.file(resolve, reject));
    return [{file, relative: entry.fullPath.slice(1)}];
  }
  if (!entry.isDirectory) return [];
  const reader = entry.createReader();
  const files = [];
  for (;;) {
    const entries = await new Promise((resolve, reject) => reader.readEntries(resolve, reject));
    if (!entries.length) {
      return files.length ? files : [{file: new File([], entry.name), relative: entry.fullPath.slice(1) + '/'}];
    }
    for (const child of entries) files.push(...await readDroppedEntry(child));
  }
}

let uploading = 0;
let transferFrame = 0;

function enqueueUploads(files, destination, prefix) {
  const keys = new Set();
  for (const {file, relative} of files) {
    const key = prefix + relative;
    if (keys.has(key)) {
      notify('Two selected files have the same upload path.');
      return;
    }
    keys.add(key);
  }
  for (const {file, relative} of files) {
    const tooLarge = file.size > 5_000_000_000;
    const key = prefix + relative;
    model.transfers.push({direction: 'upload', title: relative, file, target: {...destination, key}, prefix,
      location: 's3://' + destination.bucket + '/' + key, status: tooLarge ? 'error' : 'queued',
      message: tooLarge ? 'Choose a file up to 5 GB.' : 'Queued', progress: 0});
  }
  model.transferOpen = true;
  startUploads();
}

function startUploads() {
  for (const item of model.transfers) {
    if (uploading === 3) break;
    if (item.direction !== 'upload' || item.status !== 'queued') continue;
    uploading++;
    item.status = 'active';
    item.started = performance.now();
    item.message = 'Preparing upload…';
    uploadItem(item);
  }
  scheduleTransfers();
}

async function watchStorageUpload(item, ticket, monitor) {
  item.started = performance.now();
  while (!monitor.signal.aborted) {
    try {
      const transfer = await api('/api/download-progress', {ticket}, {signal: monitor.signal});
      if (monitor.signal.aborted || item.cancelRequested || transfer.status !== 'active') return;
      if (transfer.stage === 'streaming') {
        item.progress = item.file.size ? transfer.bytes / item.file.size : null;
        item.message = transferMetrics(item, transfer.bytes, item.file.size);
      } else {
        item.message = transfer.stage === 'preparing' ? 'Preparing upload for S3…' : 'Saving to S3…';
      }
      scheduleTransfers();
    } catch { /* The upload response owns the final status. */ }
    await new Promise(resolve => setTimeout(resolve, 600));
  }
}

async function uploadItem(item) {
  try {
    const {ticket} = await api('/api/upload-ticket', null, {method: 'POST'});
    item.ticket = ticket;
    if (item.cancelRequested) {
      await cancelTransfer(item);
      item.status = 'canceled';
      item.message = 'Canceled';
      return;
    }
    await new Promise(resolve => {
      const request = new XMLHttpRequest();
      const monitor = new AbortController();
      item.request = request;
      request.open('PUT', url('/api/upload', {...item.target, ticket}));
      request.setRequestHeader('X-S3UI', '1');
      request.responseType = 'json';
      request.upload.onprogress = event => {
        if (event.lengthComputable && event.total) {
          item.progress = event.loaded / event.total;
          item.message = transferMetrics(item, event.loaded, event.total);
        }
        scheduleTransfers();
      };
      request.upload.onload = () => {
        item.progress = null;
        item.message = 'Saving to S3';
        watchStorageUpload(item, ticket, monitor);
        scheduleTransfers();
      };
      request.onloadend = () => {
        monitor.abort();
        const ok = request.status >= 200 && request.status < 300;
        item.status = ok ? 'done' : item.cancelRequested ? 'canceled' : 'error';
        item.message = ok ? 'Uploaded · ' + bytes(item.file.size) :
          item.cancelRequested ? 'Canceled' : request.response?.error || 'The upload stopped.';
        if (ok && model.profile?.id === item.target.id && model.bucket === item.target.bucket &&
          item.prefix === model.prefix) scheduleRefresh();
        if (ok) item.file = null;
        resolve();
      };
      request.send(item.file);
    });
  } catch (error) {
    item.status = item.cancelRequested ? 'canceled' : 'error';
    item.message = item.cancelRequested ? 'Canceled' : error.message;
  } finally {
    item.request = null;
    uploading--;
    startUploads();
  }
}

function retryTransfer(item) {
  if (item.direction === 'download') {
    saveDownload(item);
  } else if (item.file && item.file.size <= 5_000_000_000) {
    item.ticket = null;
    item.cancelRequested = false;
    item.status = 'queued';
    item.message = 'Queued';
    item.progress = null;
    startUploads();
  }
}

let refreshTimer;
function scheduleRefresh() {
  clearTimeout(refreshTimer);
  const generation = model.generation;
  refreshTimer = setTimeout(() => {
    if (generation === model.generation) loadItems(false, true);
  }, 250);
}

function scheduleTransfers() {
  if (!transferFrame) transferFrame = requestAnimationFrame(() => { transferFrame = 0; renderTransfers(); });
}

function renderTransfers() {
  const panel = $('transfers');
  panel.hidden = !model.transfers.length;
  if (panel.hidden) return;
  const header = element('header');
  const active = model.transfers.filter(item => item.status === 'active').length;
  const queued = model.transfers.filter(item => item.status === 'queued').length;
  const failed = model.transfers.filter(item => item.status === 'error').length;
  const completed = model.transfers.filter(item => item.status === 'done').length;
  const heading = element('div', 'transfer-heading');
  const summary = [active && active + ' active', queued && queued + ' queued', failed && failed + ' failed']
    .filter(Boolean).join(' · ');
  heading.append(element('strong', '', 'Transfers'));
  if (summary) heading.append(element('small', failed && !active && !queued ? 'error' : 'muted', summary));
  header.append(heading);
  header.append(iconButton(model.transferOpen ? 'Collapse transfers' : 'Expand transfers',
    model.transferOpen ? 'chevron-down' : 'chevron-right', () => { model.transferOpen = !model.transferOpen; renderTransfers(); }));
  const previous = panel.querySelector('.transfer-list')?.scrollTop || 0;
  panel.replaceChildren(header);
  if (!model.transferOpen) return;
  const rows = element('div', 'transfer-list');
  for (const item of model.transfers.slice().reverse()) {
    const row = element('div', 'transfer-row');
    const title = element('strong', 'truncate', item.title);
    title.title = item.title;
    const direction = element('span', 'transfer-icon');
    direction.append(icon(item.direction === 'upload' ? 'arrow-up-from-line' : 'arrow-down-to-line'));
    row.append(direction);
    const content = element('div', 'transfer-content');
    const titlebar = element('div', 'transfer-title');
    titlebar.append(title);
    if (item.status === 'active' || item.status === 'queued') {
      const cancel = iconButton('Cancel ' + item.title, 'x', () => cancelTransfer(item));
      cancel.disabled = Boolean(item.cancelRequested);
      titlebar.append(cancel);
    } else {
      titlebar.append(iconButton('Remove ' + item.title + ' from transfer history', 'x', () => {
        model.transfers = model.transfers.filter(transfer => transfer !== item);
        renderTransfers();
      }));
    }
    content.append(titlebar, element('small', 'truncate muted', item.location),
      element('small', item.status === 'error' ? 'error' : item.status === 'done' ? 'success' : 'muted', item.message));
    if (['error', 'canceled'].includes(item.status) && (item.direction === 'download' ||
      (item.file && item.file.size <= 5_000_000_000))) {
      content.append(button('Retry ' + item.direction, 'button retry-download', () => retryTransfer(item), 'rotate-cw'));
    }
    if (item.status === 'active') {
      const progress = element('progress');
      progress.max = 1;
      progress.setAttribute('aria-label', 'Transfer progress for ' + item.title);
      if (item.progress !== null) progress.value = item.progress;
      content.append(progress);
    }
    row.append(content);
    rows.append(row);
  }
  const footer = element('footer');
  const count = model.transfers.length - active - queued;
  const clear = button('Clear finished', 'button secondary', () => {
    model.transfers = model.transfers.filter(item => ['queued', 'active'].includes(item.status));
    renderTransfers();
  }, 'list-x');
  clear.disabled = !count;
  footer.append(element('small', 'muted', completed ? completed + ' completed' : 'No completed transfers'), clear);
  panel.append(rows, footer);
  rows.scrollTop = previous;
}

let previewTicket = 0;
let previewEntry;
let preview;
const previewDialog = $('preview-dialog');

async function openPreview(entry) {
  const ticket = ++previewTicket;
  previewEntry = entry;
  const query = target(entry.key);
  const download = () => { previewDialog.close(); startDownload([entry]); };
  $('preview-name').textContent = name(entry);
  $('preview-size').textContent = bytes(entry.size);
  $('preview-download').onclick = download;
  $('preview-download').hidden = false;
  $('preview-tools').hidden = true;
  $('preview-footer').hidden = true;
  $('find').value = '';
  $('preview-content').replaceChildren(emptyState('file', 'Loading preview…'));
  preview = null;
  if (!previewDialog.open) previewDialog.showModal();

  const extension = ext(name(entry));
  if (extension === 'pdf' || imageTypes.includes(extension)) {
    const path = url('/api/preview', query);
    if (extension === 'pdf') {
      if (navigator.pdfViewerEnabled === false) {
        previewFallback('Your browser’s PDF viewer is unavailable.', download);
        return;
      }
      const frame = element('iframe');
      frame.title = 'PDF preview of ' + name(entry);
      frame.src = path;
      $('preview-content').replaceChildren(frame);
    } else {
      const wrapper = element('div', 'preview-image');
      const image = element('img');
      image.alt = name(entry);
      image.onerror = () => {
        if (ticket === previewTicket) previewFallback('The image could not be displayed.', download);
      };
      image.src = path;
      wrapper.append(image);
      $('preview-content').replaceChildren(wrapper);
    }
    return;
  }

  try {
    const content = await api('/api/contents', query);
    if (ticket !== previewTicket) return;
    preview = { ...content, sheet: 0, page: 0, results: [], match: 0 };
    if (content.kind === 'text') preview.lines = content.text ? content.text.split('\n') : [];
    $('preview-tools').hidden = false;
    renderPreviewData();
    searchPreview(false);
  } catch (error) {
    if (ticket === previewTicket) previewFallback(error.message, download);
  }
}

previewDialog.addEventListener('keydown', event => {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
      || event.target.matches('input, select, textarea, iframe')
      || !['ArrowLeft', 'ArrowRight'].includes(event.key)) return;
  const objects = listedEntries.filter(entry => entry.kind === 'object');
  const current = objects.findIndex(entry => entry.key === previewEntry?.key);
  const next = objects[current + (event.key === 'ArrowRight' ? 1 : -1)];
  if (current < 0 || !next) return;
  event.preventDefault();
  model.selected = next;
  updateSelection();
  openPreview(next);
});

function previewFallback(message, download) {
  $('preview-download').hidden = true;
  const link = button('Download file', 'button primary', download, 'arrow-down-to-line');
  $('preview-content').replaceChildren(emptyState('file', 'Can’t preview this file', message, link));
}

const PAGE_ROWS = 160;

function previewRows() {
  return preview.kind === 'table' ? preview.sheets[preview.sheet].rows : preview.lines;
}

function renderPreviewData() {
  if (!preview) return;
  const rows = previewRows();
  const start = preview.page * PAGE_ROWS;
  const end = Math.min(start + PAGE_ROWS, rows.length);
  const content = $('preview-content');
  const footer = $('preview-footer');
  let view;
  if (preview.kind === 'table') {
    const sheet = preview.sheets[preview.sheet];
    view = element('table', 'data-table');
    const header = view.createTHead().insertRow();
    header.append(element('th', '', '#'));
    for (const [column, label] of sheet.headers.entries()) {
      const cell = element('th', '', label);
      cell.id = 'cell-header-' + column;
      cell.scope = 'col';
      cell.title = label;
      header.append(cell);
    }
    const body = view.createTBody();
    for (let row = start; row < end; row++) {
      const line = body.insertRow();
      line.insertCell().textContent = row + 1;
      for (let column = 0; column < sheet.headers.length; column++) {
        const cell = line.insertCell();
        cell.id = cellId(row, column);
        cell.textContent = rows[row][column] || '';
        if (cell.textContent) cell.title = cell.textContent;
      }
    }
  } else {
    view = element('div', 'text-preview');
    for (let row = start; row < end; row++) {
      const line = element('div', '', rows[row]);
      line.id = cellId(row, 0);
      view.append(line);
    }
  }
  content.replaceChildren(rows.length || (preview.kind === 'table' && preview.sheets[preview.sheet].headers.length)
    ? view : emptyState('file', 'This file is empty'));
  content.scrollTop = 0;
  const tabs = element('div', 'sheet-tabs');
  if (preview.kind === 'table' && preview.excel) {
    const sheetScroll = footer.querySelector('.sheet-tabs')?.scrollLeft || 0;
    for (const [index, sheet] of preview.sheets.entries()) {
      const tab = button(sheet.name, 'button' + (preview.sheet === index ? ' secondary' : ''), () => {
        preview.sheet = index;
        preview.page = 0;
        renderPreviewData();
        searchPreview(true);
      });
      tab.setAttribute('aria-pressed', String(preview.sheet === index));
      tabs.append(tab);
    }
    requestAnimationFrame(() => {
      tabs.scrollLeft = sheetScroll;
      tabs.querySelector('[aria-pressed=true]')?.scrollIntoView({block: 'nearest', inline: 'nearest'});
    });
  }
  const pagination = element('div', 'sheet-tabs');
  const partial = preview.kind === 'table' ? preview.sheets[preview.sheet].truncated || preview.more_sheets : preview.truncated;
  const unit = preview.kind === 'table' ? 'rows' : 'lines';
  const range = rows.length > PAGE_ROWS ? (start + 1) + '–' + end + ' of ' : '';
  const columns = preview.kind === 'table' ? ' · ' + preview.sheets[preview.sheet].headers.length + ' columns' : '';
  pagination.append(element('span', '', (partial ? 'Partial preview · ' : '') + range + countFormat.format(rows.length) + ' ' + unit + columns));
  if (rows.length > PAGE_ROWS) {
    const previous = iconButton('Previous page', 'chevron-left', () => changePreviewPage(-1));
    previous.disabled = !preview.page;
    const next = iconButton('Next page', 'chevron-right', () => changePreviewPage(1));
    next.disabled = end >= rows.length;
    pagination.append(previous, next);
  }
  footer.replaceChildren(tabs, pagination);
  footer.hidden = false;
  paintMatches(false);
}

function changePreviewPage(delta) {
  preview.page += delta;
  renderPreviewData();
}

function cellId(row, column) { return row === -1 ? 'cell-header-' + column : 'cell-' + row + '-' + column; }

function searchPreview(jump = true) {
  if (!preview) return;
  const term = $('find').value.trim().toLowerCase();
  const matches = [];
  if (term) {
    const rows = previewRows();
    if (preview.kind === 'table' && !preview.excel) {
      preview.sheets[preview.sheet].headers.forEach((value, column) => {
        if (value.toLowerCase().includes(term)) matches.push([-1, column]);
      });
    }
    rows.forEach((row, index) => {
      const values = preview.kind === 'text' ? [row] : row;
      values.forEach((value, column) => {
        if (value.toLowerCase().includes(term)) matches.push([index, column]);
      });
    });
  }
  preview.results = matches;
  preview.match = 0;
  paintMatches(jump);
}

function paintMatches(jump) {
  if (!preview) return;
  const count = preview.results.length;
  $('find-status').textContent = count ? (preview.match + 1) + ' of ' + count : $('find').value.trim() ? 'No matches' : '';
  $('find-prev').disabled = count < 2;
  $('find-next').disabled = count < 2;
  const current = preview.results[preview.match];
  if (current && jump) {
    const page = Math.max(0, Math.floor(current[0] / PAGE_ROWS));
    if (preview.page !== page) {
      preview.page = page;
      renderPreviewData();
    }
  }
  for (const cell of $('preview-content').querySelectorAll('.match, .current-match')) cell.classList.remove('match', 'current-match');
  const start = preview.page * PAGE_ROWS;
  for (const [row, column] of preview.results) {
    if (row === -1 || (row >= start && row < start + PAGE_ROWS)) $(cellId(row, column))?.classList.add('match');
  }
  if (current) {
    const cell = $(cellId(...current));
    cell?.classList.add('current-match');
    if (jump) cell?.scrollIntoView({block: 'center', inline: 'nearest'});
  }
}

function stepMatch(step) {
  if (!preview?.results.length) return;
  preview.match = (preview.match + step + preview.results.length) % preview.results.length;
  paintMatches(true);
}

$('find').oninput = () => searchPreview();
$('find').onkeydown = event => {
  if (event.key === 'Enter') { event.preventDefault(); stepMatch(event.shiftKey ? -1 : 1); }
};
$('find-prev').onclick = () => stepMatch(-1);
$('find-next').onclick = () => stepMatch(1);
previewDialog.addEventListener('close', () => {
  previewTicket++;
  preview = null;
  $('preview-content').replaceChildren();
  const index = listedEntries.findIndex(entry => entry.kind === 'object' && entry.key === previewEntry?.key);
  if (index >= 0) {
    if (tableWindow && (index < tableWindow.start || index >= tableWindow.end)) {
      listing.scrollTop = index * tableRowHeight;
      renderTableWindow();
    }
    listingRows.find(({entry}) => entry === listedEntries[index])?.row.focus();
  }
  previewEntry = null;
});

document.addEventListener('keydown', event => {
  if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== 'f') return;
  if (previewDialog.open && !$('preview-tools').hidden) {
    event.preventDefault();
    $('find').select();
  }
});

async function start() {
  renderLocation();
  renderListing();
  try {
    model.profiles = await api('/api/connections');
    renderPins();
    if (model.profiles.length) selectProfile(model.profiles[0]);
    else renderConnections();
  } catch (error) {
    $('listing-content').replaceChildren(emptyState('circle-alert', 'Couldn’t connect to S3UI', error.message,
      button('Retry', 'button secondary', start)));
  }
}

start();

const loadedVersion = document.querySelector('meta[name="s3ui-live-reload"]')?.content;
if (loadedVersion) {
  const timer = setInterval(async () => {
    try {
      const response = await fetch('/__dev/version');
      if (response.ok && await response.text() !== loadedVersion) {
        clearInterval(timer);
        window.location.reload();
      }
    } catch {
      // The watcher may be restarting the server.
    }
  }, 1000);
}
