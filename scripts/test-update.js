// The in-app update, driven inside the real window. Debug builds run this file
// each time the page loads (see scripts/test-update.sh).
// First run: the app is the old version. A tampered file must be refused, the
// real file then downloads, the Update button appears, and pressing it makes
// the app close and reopen. Second run: this file runs again in the reopened
// app, which must now be the new version.
(async () => {
  if (window.__puriTest) return;
  window.__puriTest = true;

  const OLD = '__OLD__';
  const NEW = '__NEW__';
  const NOTES = '__NOTES__';
  // Live mode: the manifest and the file come from GitHub, so there is no tampered file and no test note.
  const LIVE = '__LIVE__' === '1';
  const invoke = window.__TAURI__.core.invoke;
  const sleep = ms => new Promise(r => setTimeout(r, ms));
  const log = [];
  const report = (stage, extra = {}) => invoke('test_report', { text: JSON.stringify({ stage, ...extra, log }, null, 1) });
  const stage = async (name, data = {}) => { log.push({ stage: name, ...data }); await report(name); };
  const waitFor = async (fn, what, timeout = 20000) => {
    const end = Date.now() + timeout;
    for (;;) {
      const v = await fn();
      if (v) return v;
      if (Date.now() > end) throw new Error('timed out waiting for: ' + what);
      await sleep(100);
    }
  };
  const q = sel => document.querySelector(sel);
  const expect = (cond, message) => { if (!cond) throw new Error('expected: ' + message); };
  const status = () => invoke('update_status');
  const state = name => async () => (await status()).state === name;

  try {
    const first = await status();
    await waitFor(() => !q('#verBtn').hidden, 'the version chip');
    expect(q('#verBtn').textContent === 'v' + first.current, 'the chip shows the running version');

    if (first.current === NEW) {
      // Second run: the app that reopened by itself after installing.
      await waitFor(state('up_to_date'), 'the automatic check finds nothing newer', 40000);
      expect(q('#updateBtn').hidden, 'no Update button once updated');
      q('#verBtn').click();
      await waitFor(() => q('#upModal') && q('#upModal').dataset.state === 'up_to_date', 'the dialog says up to date');
      expect(q('#upCurrent').textContent.includes(NEW), 'the dialog shows the new version');
      await report('done', { version: first.current });
      return;
    }

    expect(first.current === OLD, `starts as ${OLD} (got ${first.current})`);
    expect(first.state !== 'unsupported', 'the updater is on when the test sets PURI_UPDATE_ENDPOINT');
    await stage('opened', { version: first.current });

    if (LIVE) {
      await waitFor(state('ready'), 'the published file downloads and verifies', 300000);
      q('#verBtn').click();
    } else {
    // The automatic check finds the new version; the served file is one byte off.
    await waitFor(state('failed'), 'the tampered file is refused', 90000);
    const refused = await status();
    expect(refused.error === 'signature', `refused for its signature (got ${refused.error}: ${refused.detail})`);
    expect(q('#updateBtn').hidden, 'no Update button for a refused file');
    q('#verBtn').click();
    await waitFor(() => q('#upError'), 'the dialog explains the failure');
    await stage('rejected', { message: q('#upError').textContent });

    // The runner now serves the real file. "Check for updates" tries again.
    await sleep(4000);
    q('#upAction').click();
    await waitFor(state('ready'), 'the real file downloads and verifies', 120000);
    }
    await waitFor(() => q('#upModal').dataset.state === 'ready', 'the dialog offers the update');
    expect(q('#upModal').textContent.includes(NEW), 'the dialog names the new version');
    expect(LIVE || q('#upModal').textContent.includes(NOTES), 'the dialog shows the notes from the manifest');
    q('#modalBody [data-close]').click();
    expect(!q('#updateBtn').hidden, 'the Update button is in the top bar');
    q('#updateBtn').click();
    await waitFor(() => q('#upAction') && !q('#upAction').disabled, 'the Update button opens the dialog');
    await stage('ready', { version: (await status()).version });

    await stage('confirm');
    q('#upAction').click();
    // From here the app installs and restarts; a failure comes back as a status.
    await sleep(30000);
    throw new Error('the app did not restart: ' + JSON.stringify(await status()));
  } catch (e) {
    log.push({ error: String(e && e.message || e) });
    await report('FAILED', { error: String(e && e.message || e) });
  }
})();
