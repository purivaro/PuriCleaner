// Takes the README screenshots (docs/images/*.png) from the real UI with
// sample data: every /api call is answered here, so no real folder, app or
// process of this computer appears in the pictures.
//
//   ./scripts/dev-web.sh /tmp &          (any folder: the server only serves ui/)
//   NODE_PATH=~/Dev/node_modules node scripts/readme-screenshots.js
// Needs Playwright (any install; NODE_PATH points at it).
const { chromium } = require('playwright');
const path = require('path');

const GB = 1000 ** 3;
const NOW = Math.floor(Date.now() / 1000);
const DAY = 86400;
const URL_ = process.env.PURI_URL || 'http://127.0.0.1:7171/#t=dev';
const OUT = path.join(__dirname, '..', 'docs', 'images');

/* ─── Disk map ──────────────────────────────────────────────── */

let nextId = 10;
// [name, GB, category, children?, {status, rec}]
function tile(name, gb, cat, kids = [], extra = {}) {
  return {
    id: nextId++, name, kind: 'dir', size: gb * GB, files: Math.round(gb * 4200), cat,
    status: extra.status || null, rec: extra.rec || null, contains: extra.contains || null,
    children: kids,
  };
}
const safe = rec => ({ status: 'safe', rec });
const review = rec => ({ status: 'review', rec });

const home = [
  tile('Library', 168, 'sdk', [
    tile('Developer', 74, 'sdk', [], { contains: [18.4 * GB, 24.6 * GB] }),
    tile('Application Support', 31, 'dev', [], { contains: [5.1 * GB, 0] }),
    tile('Caches', 18, 'pkg', [], safe('app-caches')),
    tile('Containers', 14, 'dev'),
    tile('Android', 12, 'sdk'),
    tile('Group Containers', 9, 'dev'),
    tile('Mail', 6, 'docs'),
  ], { contains: [28 * GB, 24.6 * GB] }),
  tile('Dev', 142, 'code', [
    tile('my-app', 38, 'code', [], { contains: [6.7 * GB, 4.2 * GB] }),
    tile('website', 27, 'code', [], { contains: [0, 3.1 * GB] }),
    tile('mobile', 24, 'code', [], { contains: [0, 4 * GB] }),
    tile('api-server', 16, 'code'),
    tile('design-system', 11, 'code'),
    tile('playground', 8, 'code'),
    tile('notes', 5, 'code'),
  ], { contains: [6.7 * GB, 11.3 * GB] }),
  tile('Pictures', 64, 'docs', [
    tile('Photos Library.photoslibrary', 58, 'docs'),
    tile('Screenshots', 4, 'docs'),
  ]),
  tile('Movies', 38, 'docs', [tile('Final Cut', 24, 'docs'), tile('Recordings', 14, 'docs')]),
  tile('Documents', 31, 'docs', [tile('Projects', 12, 'docs'), tile('Books', 8, 'docs'), tile('Archive', 7, 'docs')]),
  tile('Downloads', 14, 'docs', [tile('Installers', 5, 'docs'), tile('Videos', 4, 'docs'), tile('Old', 3, 'docs')],
    { contains: [0, 6.2 * GB] }),
  tile('.npm', 9.6, 'pkg', [], safe('npm')),
  tile('.ollama', 8.9, 'ai', [], review('ai-models')),
  tile('.gradle', 7.2, 'pkg', [], safe('gradle')),
  tile('.cache', 6.1, 'pkg', [], { contains: [2.9 * GB, 0] }),
  tile('.vscode', 2.4, 'dev'),
];
const HOME_GB = 495;
const homeNode = {
  id: 1, name: '~', path: '~', kind: 'dir', size: HOME_GB * GB, files: 2904118, newest: NOW, cat: 'docs',
  status: null, rec: null, whole_mac: true,
  crumbs: [{ id: 0, name: '/' }, { id: 1, name: '~' }],
  children: home,
};
const rootNode = {
  id: 0, name: '/', path: '/', kind: 'dir', size: 616 * GB, files: 3812450, newest: NOW, cat: 'sys',
  status: null, rec: null, whole_mac: true, crumbs: [{ id: 0, name: '/' }],
  children: [
    { ...tile('~', HOME_GB, 'docs', home.slice(0, 6)), id: 1 },
    { kind: 'system', size: 257 * GB, cat: 'sys' },
    tile('/Applications', 52.4, 'apps'),
    tile('/Library', 41, 'sys'),
    tile('/opt/homebrew', 19, 'dev'),
  ],
};

const overview = {
  root: '/', whole_mac: true, target: 'whole', volume_name: null, os: 'macos',
  disk_total: 994 * GB, disk_free: 121 * GB, scanned: 616 * GB, home_size: HOME_GB * GB,
  files: 3812450, unreadable: 0, unreadable_all: 0, elevated: false, scan_ms: 21400,
  cats: { docs: 158 * GB, code: 142 * GB, sdk: 123 * GB, ai: 8.9 * GB, pkg: 43 * GB, apps: 52.4 * GB, dev: 60 * GB, sys: 28.7 * GB },
};

let itemId = 5000;
function rec(id, level, th, en, hint, gb, n) {
  const items = Array.from({ length: n }, (_, i) => ({
    id: itemId++, path: hint.split(',')[0].trim(), label: null, size: (gb * GB) / n, files: 1200,
    newest: NOW - 40 * DAY, last_used: null, sims: null, action: { kind: 'remove' },
  }));
  return { id, level, title_th: th, title_en: en, desc_th: '', desc_en: '', hint, command: null, size: gb * GB, items };
}
const recs = [
  rec('xcode-derived', 'safe', 'Xcode DerivedData', 'Xcode DerivedData', '~/Library/Developer/Xcode/DerivedData', 18.4, 1),
  rec('npm', 'safe', 'แคช npm', 'npm cache', '~/.npm', 9.6, 3),
  rec('gradle', 'safe', 'แคช Gradle', 'Gradle caches', '~/.gradle', 7.2, 4),
  rec('js-build', 'safe', 'ไฟล์ build ของ Next.js / Turbo', 'Next.js / Turbo build output', '*/.next, .turbo', 6.7, 12),
  rec('app-caches', 'safe', 'แคชของเบราว์เซอร์และแอป Electron', 'Browser and Electron app caches', '~/Library/Application Support/*/Cache', 5.1, 46),
  rec('pip', 'safe', 'แคช pip / uv / Poetry', 'pip / uv / Poetry caches', '~/.cache/uv, ~/Library/Caches/pip', 2.9, 2),
  rec('simulators', 'review', 'iOS Simulator', 'iOS Simulators', '~/Library/Developer/CoreSimulator', 24.6, 8),
  rec('idle-deps', 'review', 'node_modules / Pods ในโปรเจคที่ไม่ได้แตะนาน', 'node_modules & Pods in idle projects', '*/node_modules, */Pods', 11.3, 64),
  rec('ai-models', 'review', 'โมเดล AI ในเครื่อง', 'Local AI models', '~/.ollama', 8.9, 3),
  rec('downloads', 'review', 'ไฟล์ติดตั้งใน Downloads', 'Installers in Downloads', '~/Downloads', 3.2, 9),
];

/* ─── Apps ──────────────────────────────────────────────────── */

function app(name, version, gb, dataGb, usedDaysAgo, running = false) {
  return {
    key: '/Applications/' + name + '.app', name, version, id: 'com.example.' + name.toLowerCase().replace(/\W/g, ''),
    path: '/Applications/' + name + '.app', size: gb * GB,
    last_used: usedDaysAgo == null ? null : NOW - usedDaysAgo * DAY, installed: NOW - 400 * DAY,
    running, can_remove: true, locked: null, extension: false,
    leftovers: dataGb ? [{ path: '~/Library/Application Support/' + name, size: dataGb * GB, sure: true, admin: false, kind: 'support' }] : [],
    leftover_size: dataGb * GB,
  };
}
const apps = {
  loading: false, done: 14, total: 14, orphans: [],
  job: { cancelled: false, errors: [], finished: false, freed: 0, moved: 0, name: '', removed_app: false, running: false, step: '', still_open: false },
  apps: [
    app('Xcode', '26.1', 12.4, 21.8, 0, true),
    app('Video Editor Pro', '11.2', 6.3, 9.4, 3),
    app('Docker Desktop', '4.52', 2.1, 11.7, 1, true),
    app('Design Studio', '8.0', 3.8, 4.6, 0, true),
    app('Game Engine', '2025.3', 7.9, 0.6, 210),
    app('Android Studio', '2026.1', 2.9, 3.4, 12),
    app('Music Maker', '10.8', 2.4, 3.1, 150),
    app('Code Editor', '1.106', 0.6, 2.9, 0, true),
    app('Web Browser', '142.0', 1.2, 1.9, 0, true),
    app('Team Chat', '4.47', 0.5, 1.6, 0, true),
    app('Photo Retouch', '6.4', 1.7, 0.2, 96),
    app('Notes Plus', '3.2', 0.3, 0.9, 2),
    app('Screen Recorder', '5.1', 0.4, 0.1, 61),
    app('Puri Cleaner', '0.8.0', 0.03, 0, 0, true),
  ],
};
Object.assign(apps.apps[apps.apps.length - 1], { can_remove: false, locked: 'self' });

/* ─── Memory ────────────────────────────────────────────────── */

const proc = (name, gb, cpu, processes, hours, kind = 'app') => ({
  key: '/Applications/' + name + '.app', name, path: '/Applications/' + name + '.app', kind,
  memory: gb * GB, cpu, processes, running_for: hours * 3600, can_quit: kind === 'app',
});
const memory = {
  total: 32 * GB, used: 23.6 * GB, available: 8.4 * GB, pressure: 'normal', swap_total: 4 * GB, swap_used: 1.3 * GB,
  apps: [
    proc('Web Browser', 5.8, 6.2, 42, 71), proc('Xcode', 4.1, 12.5, 18, 26), proc('Code Editor', 3.2, 3.1, 31, 52),
    proc('Docker Desktop', 2.9, 1.4, 9, 120), proc('Design Studio', 1.8, 0.8, 7, 9), proc('Team Chat', 1.1, 0.3, 6, 71),
    proc('Video Editor Pro', 0.9, 0.0, 4, 3), proc('Mail', 0.6, 0.1, 3, 120), proc('Notes Plus', 0.4, 0.0, 2, 30),
    proc('Music', 0.3, 0.2, 2, 14), proc('Terminal', 0.2, 0.1, 5, 96), proc('Puri Cleaner', 0.1, 0.4, 1, 0.1),
  ],
};

/* ─── Answers ───────────────────────────────────────────────── */

const idle = { current: '', done: 0, errors: [], finished: false, freed: 0, mode: '', moved: 0, running: false, total: 0 };
const answers = {
  status: () => ({ target: { kind: 'whole', id: null, name: null }, phase: 'ready', error: null, files: 3812450, dirs: 512000,
    bytes: 616 * GB, errors: 0, current: '', waiting: [], elapsed_ms: 21400, clean: idle }),
  overview: () => overview,
  recommendations: () => recs,
  node: a => (a.id === 1 ? homeNode : rootNode),
  volumes: () => ({ target: 'whole', current: null, volumes: [
    { id: '/Volumes/Backup', name: 'Backup', total: 2000 * GB, free: 640 * GB },
    { id: '/Volumes/Projects SSD', name: 'Projects SSD', total: 1000 * GB, free: 212 * GB },
  ] }),
  apps: () => apps,
  memory: () => memory,
  ai_status: () => ({ installed: true, logged_in: true, models: ['sonnet'], path: '/usr/local/bin/claude', version: '' }),
};

(async () => {
  // PURI_CHROME: a Chromium binary, when Playwright's own download is missing.
  const browser = await chromium.launch(process.env.PURI_CHROME ? { executablePath: process.env.PURI_CHROME } : {});
  const ctx = await browser.newContext({ viewport: { width: 1200, height: 780 }, deviceScaleFactor: 2, colorScheme: 'light', locale: 'th-TH' });
  const page = await ctx.newPage();
  await page.route('**/api/*', async route => {
    const cmd = new URL(route.request().url()).pathname.split('/').pop();
    let args = {};
    try { args = route.request().postDataJSON() || {}; } catch (_) {}
    const fn = answers[cmd];
    await route.fulfill({ contentType: 'application/json', body: JSON.stringify(fn ? fn(args) : {}) });
  });
  await page.addInitScript(() => {
    localStorage.setItem('puri-lang', 'th');
    localStorage.setItem('puri-theme', 'light');
    localStorage.setItem('puri-tab', 'disk');
    localStorage.setItem('puri-view', 'category');
    localStorage.setItem('puri-apps-sort', 'size');
  });
  const shot = async name => {
    await page.waitForTimeout(900);
    await page.screenshot({ path: path.join(OUT, name + '.png') });
    console.log('wrote', name + '.png');
  };

  await page.goto(URL_);
  await page.waitForSelector('#app:not([hidden])');
  await page.evaluate(() => navigate(1));
  await page.mouse.move(5, 5);
  await shot('disk-map');

  await page.click('#diskBtn');
  await page.waitForSelector('#menu:not([hidden])');
  await shot('other-disks');
  await page.keyboard.press('Escape');

  await page.click('[data-tab=apps]');
  await page.waitForSelector('.app-row');
  await shot('apps');

  await page.click('[data-tab=mem]');
  await page.waitForSelector('#memView .mem-row');
  await shot('memory');
  await browser.close();
})().catch(e => { console.error(e); process.exit(1); });
