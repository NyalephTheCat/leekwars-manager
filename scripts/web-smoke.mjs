// Headless smoke test of the built web frontend, against the demo server (mock site,
// made-up accounts: no real account is ever involved).
//
//   node scripts/web-smoke.mjs <launch URL> [screenshot dir]
//
// Drives a headless Chromium over the DevTools protocol (Node >= 22: built-in WebSocket and
// fetch, no package). The browser is $CHROME, else chromium / google-chrome on the PATH, else
// a Playwright download in ~/.cache/ms-playwright. `just web-smoke` starts the demo and runs it.

import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';

const [launch, shots] = process.argv.slice(2);
if (!launch || !launch.includes('#launch=')) {
  console.error('usage: node scripts/web-smoke.mjs <launch URL> [screenshot dir]');
  process.exit(2);
}
const base = launch.split('#')[0].replace(/\/$/, '');

function findChrome() {
  if (process.env.CHROME) return process.env.CHROME;
  for (const name of ['chromium', 'chromium-browser', 'google-chrome', 'google-chrome-stable']) {
    try {
      return execFileSync('which', [name]).toString().trim();
    } catch {}
  }
  const cache = join(homedir(), '.cache', 'ms-playwright');
  if (existsSync(cache)) {
    for (const dir of readdirSync(cache).sort().reverse()) {
      for (const rel of ['chrome-headless-shell-linux64/chrome-headless-shell', 'chrome-linux64/chrome', 'chrome-linux/chrome']) {
        const path = join(cache, dir, rel);
        if (existsSync(path)) return path;
      }
    }
  }
  return null;
}

const chrome = findChrome();
if (!chrome) {
  console.error('no Chromium found: set CHROME (the manual check in docs/web.md applies instead)');
  process.exit(3);
}

const profile = mkdtempSync(join(tmpdir(), 'lw-smoke-'));
const browser = spawn(chrome, [
  '--headless', '--no-sandbox', '--disable-gpu', '--remote-debugging-port=0',
  `--user-data-dir=${profile}`, '--window-size=1400,1000', 'about:blank',
], { stdio: ['ignore', 'ignore', 'pipe'] });

const wsUrl = await new Promise((resolve, reject) => {
  let err = '';
  browser.stderr.on('data', (d) => {
    err += d;
    const m = err.match(/DevTools listening on (ws:\/\/\S+)/);
    if (m) resolve(m[1]);
  });
  browser.on('exit', () => reject(new Error(`browser exited: ${err}`)));
  setTimeout(() => reject(new Error('browser did not start')), 20000);
});
const port = new URL(wsUrl).port;
const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const page = targets.find((t) => t.type === 'page');
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener('open', r, { once: true }));

let nextId = 0;
const pending = new Map();
const consoleErrors = [];
ws.addEventListener('message', (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id !== undefined && pending.has(msg.id)) {
    pending.get(msg.id)(msg);
    pending.delete(msg.id);
  } else if (msg.method === 'Runtime.exceptionThrown') {
    consoleErrors.push(msg.params.exceptionDetails.text);
  } else if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') {
    consoleErrors.push(msg.params.args.map((a) => a.value ?? a.description).join(' '));
  }
});
function send(method, params = {}) {
  const id = ++nextId;
  ws.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve) => pending.set(id, resolve));
}
async function evaluate(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.text);
  return r.result?.result?.value;
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitFor(what, expression, timeout = 15000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    if (await evaluate(expression).catch(() => false)) return;
    await sleep(150);
  }
  const text = await evaluate('document.body.innerText').catch(() => '?');
  throw new Error(`timed out waiting for ${what}; page text:\n${text.slice(0, 1500)}`);
}
const hasText = (t) => `document.body.innerText.includes(${JSON.stringify(t)})`;
async function click(selector, text) {
  const ok = await evaluate(`(() => {
    const els = [...document.querySelectorAll(${JSON.stringify(selector)})];
    const el = els.find((e) => ${JSON.stringify(text ?? '')} === '' || e.textContent.includes(${JSON.stringify(text ?? '')}));
    if (!el || el.disabled) return false;
    el.click();
    return true;
  })()`);
  if (!ok) throw new Error(`nothing to click: ${selector} ${text ?? ''}`);
}
async function type(selector, value) {
  await evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    el.value = ${JSON.stringify(value)};
    el.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
}
async function shot(name) {
  if (!shots) return;
  const r = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(join(shots, `${name}.png`), Buffer.from(r.result.data, 'base64'));
}
async function go(path, expect) {
  await click(`nav a[href="${path}"]`);
  await waitFor(expect, hasText(expect));
}

const steps = [];
async function step(name, run) {
  try {
    await run();
    steps.push(`ok   ${name}`);
  } catch (e) {
    steps.push(`FAIL ${name}: ${e.message}`);
    throw e;
  }
}

let failed = false;
try {
  await send('Page.enable');
  await send('Runtime.enable');
  await step('connects with the launch link and shows the dashboard', async () => {
    await send('Page.navigate', { url: launch });
    await waitFor('the dashboard', hasText('Farmer7'));
    if (await evaluate('location.hash !== ""')) throw new Error('the launch token stayed in the address bar');
    if (await evaluate('document.querySelector(".error") !== null')) throw new Error('an error is shown');
    await shot('dashboard');
  });
  await step('the key is kept: a reload stays connected', async () => {
    await send('Page.navigate', { url: `${base}/` });
    await waitFor('the dashboard after reload', hasText('Farmer8'));
  });
  await step('leek page: assign an AI, confirm the plan in two presses', async () => {
    await click('a', 'Sprout');
    await waitFor('the leek page', hasText('Characteristics'));
    await shot('leek');
    await type('input[placeholder="folder/main.ls"]', 'verdant/main.ls');
    await click('button', 'Plan assigning it');
    await waitFor('the plan', hasText('Give leek Sprout the AI'));
    await waitFor('the calls', hasText('POST leek/set-ai'));
    await shot('plan');
    await click('.overlay button.primary', 'Confirm');
    await waitFor('the armed button', hasText('Send 1 call(s) now'));
    await click('.overlay button.primary', 'Send');
    await waitFor('the outcome', hasText('Plan executed'));
    await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
    await waitFor('the overlay to close', 'document.querySelector(".overlay") === null');
  });
  await step('plans page: history shows the execution', async () => {
    await go('/plans', 'History');
    await waitFor('the executed event', 'document.querySelector(".badge.event-executed") !== null');
    await shot('plans');
  });
  await step('market: a purchase becomes a plan with its cost', async () => {
    await go('/market', 'potion_restat');
    await click('button', 'Plan purchase');
    await waitFor('the purchase plan', hasText('Buy 1 × potion_restat'));
    await waitFor('the cost risk', hasText('spends 500000 habs'));
    await shot('market-plan');
    await click('.overlay button', 'Discard');
    await waitFor('the discarded plan', 'document.querySelector(".overlay .badge.state-discarded") !== null');
    await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  });
  await step('forge: preview odds, then plan', async () => {
    await go('/forge', 'Recipe');
    await type('input[type="number"]', '1');
    await click('button', 'Preview odds');
    await waitFor('the odds', hasText('Breaks'));
    await shot('forge');
    await click('button', 'Plan the alteration');
    await waitFor('the alteration plan', hasText('Alter core'));
    await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
  });
  await step('AI sync: compare with the local tree', async () => {
    await go('/ai', 'Folder on the accounts');
    await click('button', 'Compare with the local tree');
    await waitFor('the comparison', hasText('only in the local tree'));
    await shot('ai');
  });
  await step('fights: harvest counts', async () => {
    await go('/fights', 'Recent fights');
    await click('button', 'Harvest every account');
    await waitFor('the report', hasText('missing'));
    await shot('fights');
  });
  await step('sessions: status per account', async () => {
    await go('/sessions', 'Sessions');
    await waitFor('the session state', hasText('no session'));
    await shot('sessions');
  });
  await step('routines: a dry-run preview of the daily routine', async () => {
    await go('/routines', 'Recent runs');
    await waitFor('the routine', hasText('garden, tournaments, harvest'));
    await click('button', 'Preview (dry run)');
    await waitFor('the report', hasText('dry run: nothing stored or sent'));
    await waitFor('a pre-approved item', 'document.body.innerText.toLowerCase().includes("would run")');
    await shot('routines');
  });
  await step('account card: garden & tournaments, a garden fight plan', async () => {
    await go('/', 'Farmer7');
    await click('details.daily summary');
    await waitFor('the counters', hasText('garden fights 42/100'));
    await click('details.daily button', 'Plan farmer fights');
    await waitFor('the fight plan', hasText('farmer garden fights'));
    await waitFor('the opponent chosen at execution', hasText('<opponent: weakest>'));
    await shot('garden-plan');
    await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))`);
    await waitFor('the overlay to close', 'document.querySelector(".overlay") === null');
  });
  await step('keyboard: 1 goes to the dashboard, t toggles the theme', async () => {
    const before = await evaluate('document.documentElement.dataset.theme || ""');
    await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 't' }))`);
    const after = await evaluate('document.documentElement.dataset.theme || ""');
    if (before === after) throw new Error('theme unchanged');
    await evaluate(`window.dispatchEvent(new KeyboardEvent('keydown', { key: '1' }))`);
    await waitFor('the dashboard', hasText('Farmer7'));
    await shot('dashboard-other-theme');
  });
  await step('no script error', async () => {
    if (consoleErrors.length) throw new Error(consoleErrors.join('\n'));
  });
} catch {
  failed = true;
} finally {
  console.log(steps.join('\n'));
  ws.close();
  browser.kill();
  await new Promise((r) => browser.once('exit', r));
  rmSync(profile, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
