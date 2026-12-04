// Execute the real injected scripts and pinned public recipes without accounts.
const assert = require('node:assert/strict');
const { readFileSync, existsSync } = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const { test } = require('node:test');

const root = path.resolve(__dirname, '..');
const native = readFileSync(path.join(root, 'src-tauri/src/services/webview.rs'), 'utf8');
const raw = name => native.match(new RegExp(`const ${name}: &str = r#"([\\s\\S]*?)"#;`))[1];
const preamble = readFileSync(path.join(root, 'src-tauri/src/recipe_preamble.js'), 'utf8');
const poll = readFileSync(path.join(root, 'src-tauri/src/service_badge_poll.js'), 'utf8');
const bridgePath = path.join(root, 'src-tauri/src/service_badges.js');
const bridge = existsSync(bridgePath) ? readFileSync(bridgePath, 'utf8') : '';
const badgeNative = readFileSync(path.join(root, 'src-tauri/src/service_badges.rs'), 'utf8');
const scopedAdapter = (name) =>
  badgeNative.match(new RegExp('const ' + name.toUpperCase() + '_SCOPE: &str = r#"([\\s\\S]*?)"#;'))?.[1];
const githubFallback = badgeNative.match(/const GITHUB_BADGE_FALLBACK_JS: &str = r#"([\s\S]*?)"#;/)?.[1] ?? '';

function environment({ loading = false, counts = {}, title = '', meta = null, nativeMarker = false, observe = true } = {}) {
  const intervals = [];
  const observers = [];
  class Observer {
    constructor(callback) { this.callback = callback; observers.push(this); }
    observe(target, options) { this.target = target; this.options = options; this.connected = true; }
    disconnect() { this.connected = false; }
    takeRecords() { return []; }
    notify() { if (this.connected) this.callback([{}]); }
  }
  const listeners = new Map();
  const document = {
    readyState: loading ? 'loading' : 'complete', title,
    querySelector(selector) {
      if (selector === 'meta[property="og:url"]') {
        return meta ? { getAttribute: () => meta } : null;
      }
      return counts[selector] ?? null;
    },
    querySelectorAll: selector => counts[selector] ?? [],
    addEventListener: (name, cb) => listeners.set(name, cb),
  };
  document.body = { nodeType: 1, ownerDocument: document, isConnected: true };
  const window = { navigator: {}, onload() {}, isTauri: nativeMarker,
    addEventListener: (name, cb) => listeners.set(name, cb),
  };
  const context = vm.createContext({ window, navigator: window.navigator, document,
    setInterval: cb => { intervals.push(cb); return intervals.length; },
    clearInterval() {}, MutationObserver: observe ? Observer : undefined, console: { warn() {} }, location: { origin: 'https://example.test' } });
  const run = script => vm.runInContext(script, context, { timeout: 2000 });
  run(bridge);
  run(raw('IPC_SHIM_JS'));
  run(poll);
  return { window, document, counts, intervals, observers, run,
    event(name, attributes = {}) { listeners.get(name)?.({ type: name, ...attributes }); },
    useRecipe(source) { run(preamble + source + raw('RECIPE_SUFFIX')); },
    recipe(name, pinned = true) { run(preamble + (pinned && name === 'github' ? githubFallback : '') + readFileSync(path.join(__dirname, 'fixtures/badges', `${name}.js`), 'utf8') + raw('RECIPE_SUFFIX')); },
    ready(value = meta) { meta = value; document.readyState = 'interactive'; listeners.get('DOMContentLoaded')?.(); },
    migratedRecipe(name) {
      const script = readFileSync(path.join(__dirname, 'fixtures/badges', name + '.js'), 'utf8');
      const adapter = scopedAdapter(name);
      assert.ok(adapter);
      run(preamble + (name === 'github' ? githubFallback : '') +
        script.replace('Ferdium.loop(getMessages);', adapter) + raw('RECIPE_SUFFIX'));
    },
    tick(ack = null, foreground = false, delivery = true, interval = 2000, notesSince = null) {
      return JSON.parse(JSON.stringify(window.__pakePollBadges(ack, foreground, delivery, interval, notesSince)));
    },
    badge() { return JSON.parse(JSON.stringify(window.__pakeBadge)); },
  };
}

test('standard badge APIs report increases, decreases and explicit zero without DOM guesses', async () => {
  const e = environment();
  assert.equal(typeof e.window.navigator.setAppBadge, 'function');
  assert.equal(await e.window.navigator.setAppBadge(12), undefined);
  assert.equal(e.window.__pakeAppBadge, 12);
  await e.window.navigator.setAppBadge(3);
  assert.equal(e.window.__pakeAppBadge, 3);
  await e.window.navigator.setAppBadge(0);
  assert.equal(e.window.__pakeAppBadge, 0);
  await e.window.navigator.setAppBadge();
  assert.equal(e.window.__pakeAppBadge, 1);
  await e.window.navigator.clearAppBadge();
  assert.equal(e.window.__pakeAppBadge, 0);
});

test('invalid standard counts reject without replacing the last valid count', async () => {
  const e = environment();
  await e.window.navigator.setAppBadge(4);
  for (const invalid of [-1, Infinity, NaN, 2 ** 64, Symbol('invalid'), 1n]) {
    await assert.rejects(e.window.navigator.setAppBadge(invalid));
    assert.equal(e.window.__pakeAppBadge, 4);
  }
  await e.window.navigator.setAppBadge('6');
  assert.equal(e.window.__pakeAppBadge, 6);
  await e.window.navigator.setAppBadge(1.9);
  assert.equal(e.window.__pakeAppBadge, 1);
  await e.window.navigator.setAppBadge(2 ** 53);
  assert.equal(e.window.__pakeAppBadge, 1_000_000);
});

test('a page that does not call the standard API keeps the recipe fallback', () => {
  const e = environment();
  assert.equal(e.window.__pakeAppBadge, undefined);
  e.recipe('discord');
  assert.deepEqual(e.badge(), { direct: 0, indirect: 0 });
});

test('recipe loops run on host polls without creating renderer timers', () => {
  const e = environment();
  e.run(preamble + 'module.exports = F => { let count = 0; F.loop(() => F.setBadge(++count)); };' + raw('RECIPE_SUFFIX'));
  assert.equal(e.window.__pakeUnread, 1);
  assert.equal(e.intervals.length, 0);
  e.tick();
  assert.equal(e.window.__pakeUnread, 2);
});

test('recipe counts retain direct/indirect components and clear both on read', () => {
  const e = environment();
  e.run(preamble + 'module.exports = F => F.setBadge(4, 7);' + raw('RECIPE_SUFFIX'));
  assert.deepEqual(e.badge(), { direct: 4, indirect: 7 });
  assert.equal(e.window.__pakeUnread, 11);
  e.window.Ferdium.setBadge(0, 0);
  assert.deepEqual(e.badge(), { direct: 0, indirect: 0 });
  assert.equal(e.window.__pakeUnread, 0);
});

test('malformed recipe counts stay finite and independently bounded', () => {
  const e = environment();
  e.run(preamble + 'module.exports = F => F.setBadge(-9, "20000000000000000000000000000");' + raw('RECIPE_SUFFIX'));
  assert.deepEqual(e.badge(), { direct: 0, indirect: 1_000_000 });
  e.window.Ferdium.setBadge(Infinity, 'garbage');
  assert.deepEqual(e.badge(), { direct: 0, indirect: 0 });
});

test('Electron message-counts objects preserve explicit clears and both components', () => {
  const e = environment();
  e.window.ipc = {};
  e.window.ipc.sendToHost('message-counts', { direct: 5, indirect: 2 });
  assert.deepEqual(e.badge(), { direct: 5, indirect: 2 });
  e.window.ipc.sendToHost('message-counts', { direct: 0, indirect: 0 });
  assert.deepEqual(e.badge(), { direct: 0, indirect: 0 });
  e.window.ipc.sendToHost('updateUnread', { count: 8 });
  assert.deepEqual(e.badge(), { direct: 8, indirect: 0 });
  e.window.ipc.sendToHost('updateBadge', 0);
  assert.deepEqual(e.badge(), { direct: 0, indirect: 0 });
  e.window.ipc.sendToHost('unrelated', 99);
  assert.equal(e.window.__pakeUnread, 0);
});

test('Discord can clear read mentions while retaining a separate unread-channel signal', () => {
  const e = environment({ title: '• Discord' });
  const selector = '[class*="lowerBadge_"] [class*="numberBadge_"]';
  e.counts[selector] = [{ textContent: '3' }];
  e.recipe('discord');
  assert.deepEqual(e.badge(), { direct: 3, indirect: 1 });
  e.counts[selector] = [];
  e.tick();
  assert.deepEqual(e.badge(), { direct: 0, indirect: 1 });
  e.document.title = 'Discord';
  e.tick();
  assert.deepEqual(e.badge(), { direct: 0, indirect: 0 });
});

test('GitHub unread/read transitions still use its pinned recipe', () => {
  const e = environment();
  const count = 'li[data-item-id="inbox"] .Counter';
  const indicator = '#AppHeader-notifications-button.AppHeader-button--hasIndicator, [data-target="notification-indicator.badge"]:not([hidden])';
  e.counts[count] = { textContent: '6' };
  e.counts[indicator] = [{}];
  e.recipe('github');
  assert.deepEqual(e.badge(), { direct: 6, indirect: 0 });
  e.counts[count] = null;
  e.counts[indicator] = [];
  e.tick();
  assert.deepEqual(e.badge(), { direct: 0, indirect: 0 });
});

test('GitHub indicator-only unread state remains visible with the default direct-only preference', () => {
  const e = environment();
  const indicator = '#AppHeader-notifications-button.AppHeader-button--hasIndicator, [data-target="notification-indicator.badge"]:not([hidden])';
  e.counts[indicator] = [{}];
  e.recipe('github');
  assert.deepEqual(e.badge(), { direct: 1, indirect: 0 });
  e.counts[indicator] = [{}, {}];
  e.tick();
  assert.deepEqual(e.badge(), { direct: 1, indirect: 0 }, 'duplicate header indicators are one unread flag');
  e.counts[indicator] = [];
  e.tick();
  assert.deepEqual(e.badge(), { direct: 0, indirect: 0 });
});

test('personal GitHub recipes keep their own direct/indirect semantics', () => {
  const e = environment();
  const indicator = '#AppHeader-notifications-button.AppHeader-button--hasIndicator, [data-target="notification-indicator.badge"]:not([hidden])';
  e.counts[indicator] = [{}];
  e.recipe('github', false);
  assert.deepEqual(e.badge(), { direct: 0, indirect: 1 });
});

test('Telegram Web K is detected after document parsing, then clears read messages', () => {
  const e = environment({ loading: true });
  e.recipe('telegram');
  assert.equal(e.intervals.length, 0, 'recipe must not initialize before metadata exists');
  const selector = '.rp:not(.is-muted)';
  e.counts[selector] = [{ dataset: { peerId: '42' }, querySelector: () => ({ textContent: '5' }) }];
  e.ready('https://web.telegram.org/k/');
  assert.equal(e.window.__pakeUnread, 5);
  e.counts[selector] = [];
  e.tick();
  assert.equal(e.window.__pakeUnread, 0);
});

test('Telegram Web A receives browser counts instead of invoking its unrelated desktop host', async () => {
  const e = environment({ nativeMarker: true });
  const workaround = readFileSync(path.join(root, 'src-tauri/src/proton_compat.rs'), 'utf8').match(/TAURI_MARKER_WORKAROUND_JS: &str = r#"([\s\S]*?)"#;/)[1];
  e.run(workaround);
  const update = count => e.window.isTauri
    ? assert.fail('Telegram must not call its own privileged desktop commands')
    : e.window.navigator.setAppBadge(count);
  await update(7);
  assert.equal(e.window.__pakeAppBadge, 7);
  await update(0);
  assert.equal(e.window.__pakeAppBadge, 0);
  assert.equal(e.window.tauri, undefined, 'no substitute privileged Telegram bridge');
});

test('fresh documents do not inherit a previous page standard badge', () => {
  const first = environment();
  first.window.navigator.setAppBadge(9);
  const second = environment();
  assert.equal(second.window.__pakeAppBadge, undefined);
  assert.equal(second.window.__pakeUnread, 0);
});

test('legacy callbacks keep immediate registration, order and repeated hidden execution', () => {
  const e = environment();
  e.useRecipe(`module.exports = F => {
    window.order = '';
    const repeated = () => { window.order += 'a'; };
    F.loop(repeated);
    F.loop(repeated);
    F.loop(() => { window.order += 'b'; });
  };`);
  assert.equal(e.window.order, 'aab');
  for (let i = 0; i < 8; i++) e.tick(null, false, false);
  assert.equal(e.window.order, 'aab'.repeat(9));
  assert.equal(e.intervals.length, 0);
});

test('custom recipe declarations do not collide with scheduler state', () => {
  const e = environment();
  e.useRecipe(`var interval = 20;
    const loops = ['recipe state'];
    const document = { extra: 1 };
    function run() { return interval + loops.length + document.extra; }
    module.exports = F => F.loop(() => F.setBadge(run()));`);
  assert.deepEqual(e.badge(), { direct: 22, indirect: 0 });
  assert.equal(e.tick().u, 22);
});

test('a scoped watch wakes for relevant DOM activity and reconnects after target replacement', () => {
  const e = environment();
  const root = () => ({ nodeType: 1, ownerDocument: e.document, isConnected: true });
  e.window.badgeNode = root();
  e.useRecipe(`module.exports = F => {
    window.runs = 0;
    F.watchBadge(() => { window.runs++; F.setBadge(window.currentCount || 0); },
      {target: () => window.badgeNode, attributes: ['aria-label']});
  };`);
  e.tick();
  assert.equal(e.window.runs, 2);
  assert.equal(e.observers.at(-1).target, e.window.badgeNode);
  assert.deepEqual(Array.from(e.observers.at(-1).options.attributeFilter), ['aria-label']);
  e.tick(); e.tick();
  assert.equal(e.window.runs, 2);
  const original = e.observers.at(-1);
  e.window.currentCount = 3;
  original.notify();
  assert.equal(original.connected, false);
  assert.equal(e.tick().u, 3);
  assert.equal(e.window.runs, 3);
  e.window.badgeNode.isConnected = false;
  e.window.badgeNode = root();
  e.tick();
  assert.equal(e.window.runs, 4);
  assert.equal(e.observers.at(-1).target, e.window.badgeNode);
  assert.equal(e.intervals.length, 0);
});

test('unobservable watches back off only when background delivery is unnecessary', () => {
  for (const observe of [true, false]) {
    const e = environment({ observe });
    e.useRecipe(`module.exports = F => {
      window.runs = 0;
      F.watchBadge(() => window.runs++, {target: () => document.body});
    };`);
    for (let i = 0; i < 12; i++) e.tick(null, false, false);
    assert(e.window.runs > 1 && e.window.runs < 13);
    assert.equal(e.observers.length, 0);
    const before = e.window.runs;
    for (let i = 0; i < 5; i++) e.tick(null, false, true);
    assert.equal(e.window.runs - before, 5);
    e.tick(null, true, false);
    assert.equal(e.window.runs - before, 6);
  }
});

test('observer shutdown and page restoration preserve a single registration', () => {
  const e = environment();
  e.window.badgeNode = { nodeType: 1, ownerDocument: e.document, isConnected: true };
  e.useRecipe(`module.exports = F => {
    window.runs = 0;
    window.unwatch = F.watchBadge(() => window.runs++, {target: () => window.badgeNode});
  };`);
  e.tick();
  e.window.__pakeStopRecipeObservers();
  assert.equal(e.observers.some(observer => observer.connected), false);
  assert.equal(e.window.runs, 2);
  e.tick();
  assert.equal(e.window.runs, 3);
  e.event('pagehide', { persisted: true });
  assert.equal(e.observers.some(observer => observer.connected), false);
  e.tick();
  assert.equal(e.window.runs, 4);
  e.window.unwatch();
  e.tick();
  assert.equal(e.window.runs, 4);
  assert.equal(e.observers.some(observer => observer.connected), false);
});

test('stable badge snapshots are acknowledged independently of notification draining', async () => {
  const e = environment();
  e.window.__pakeSetBadge(3, 4);
  assert.deepEqual(e.tick(), { u: 7, b: { direct: 3, indirect: 4 } });
  assert.equal(e.tick('7,3,4,'), null);
  new e.window.Notification('New message', {body: 'fixture'});
  assert.deepEqual(e.tick('7,3,4,'), { n: [{title: 'New message', body: 'fixture'}] });
  assert.equal(e.tick('7,3,4,'), null);
  await e.window.navigator.clearAppBadge();
  assert.deepEqual(e.tick('7,3,4,'), { u: 7, b: { direct: 3, indirect: 4 }, a: 0 });
  assert.equal(e.tick('7,3,4,0'), null);
  assert(e.tick(null), 'a new native epoch can request a full snapshot again');
});

test('migrated Discord observes a bounded server list and title and clears on changes', () => {
  const e = environment({ title: '• Discord' });
  const node = () => ({ nodeType: 1, ownerDocument: e.document, isConnected: true });
  const mentions = '[class*="lowerBadge_"] [class*="numberBadge_"]';
  e.counts['[data-list-id="guildsnav"]'] = node();
  e.counts['head > title'] = node();
  e.counts[mentions] = [{ textContent: '7' }];
  e.migratedRecipe('discord');
  assert.deepEqual(e.tick().b, { direct: 7, indirect: 1 });
  const ack = e.window.__pakeBadgeKey();
  assert.equal(e.tick(ack), null);
  assert.equal(e.observers.length, 1);

  e.counts[mentions] = [];
  e.document.title = 'Discord';
  e.observers[0].notify();
  assert.deepEqual(e.tick(ack).b, { direct: 0, indirect: 0 });
});

test('migrated GitHub refreshes a detached badge scope', () => {
  const e = environment();
  const anchor = { nodeType: 1, ownerDocument: e.document, isConnected: true };
  const button = '#AppHeader-notifications-button';
  const indicator = button + '.AppHeader-button--hasIndicator, [data-target="notification-indicator.badge"]:not([hidden])';
  e.counts[button] = anchor;
  e.counts[indicator] = [{}];
  e.migratedRecipe('github');
  assert.equal(e.tick().u, 1);
  const ack = e.window.__pakeBadgeKey();
  anchor.isConnected = false;
  e.counts[button] = null;
  e.counts[indicator] = [];
  assert.equal(e.tick(ack).u, 0);
});

test('turning on a dormant view drains old notification entries without replaying them', () => {
  const e = environment();
  e.window.__pakeNotifQueue = [
    { title: 'old', queuedAt: 9 }, { title: 'new', queuedAt: 10 },
  ];
  assert.deepEqual(e.tick(null, false, true, 2000, 10).n, [{ title: 'new', body: '' }]);
  assert.deepEqual(e.tick(e.window.__pakeBadgeKey(), false, true, 2000, 10), {});
  assert.equal(e.tick(e.window.__pakeBadgeKey()), null);
});
