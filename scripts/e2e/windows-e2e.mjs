// Windows 러너에서 앱을 실제로 띄워 보는 E2E 스모크.
//   node scripts/e2e/windows-e2e.mjs <crew.exe> <tauri-driver.exe> <msedgedriver.exe>
// 창이 뜨고 → 데몬이 붙고 → 가짜 claude 봇에 메시지를 보내 → 답이 화면에 나오는 것까지.
// CREW_HOME을 임시 폴더로 격리하고, 의존 패키지 없이 W3C WebDriver를 fetch로 직접 부른다.
import { spawn, spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, mkdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const [crewArg, driverArg, edgeArg] = process.argv.slice(2);
if (!crewArg || !driverArg || !edgeArg) {
  console.error('usage: windows-e2e.mjs <crew.exe> <tauri-driver.exe> <msedgedriver.exe>');
  process.exit(2);
}
const crew = resolve(crewArg);
const outDir = process.env.E2E_OUT || mkdtempSync(join(tmpdir(), 'crew-e2e-out-'));
mkdirSync(outDir, { recursive: true });
const home = mkdtempSync(join(tmpdir(), 'crew-e2e-home-'));
const bin = mkdtempSync(join(tmpdir(), 'crew-e2e-bin-'));
const log = (...a) => console.log('[e2e]', ...a);

// A stand-in claude, shaped as npm shapes one (claude.cmd -> node claude.js). It answers each
// stream-json user line with "E2E-ECHO: <text>", the way the live Claude does.
writeFileSync(
  join(bin, 'claude.js'),
  `const args = process.argv.slice(2);
const live = args.includes('--input-format');
const say = (o) => process.stdout.write(JSON.stringify(o) + '\\n');
const answer = (text) => {
  say({ type: 'system', subtype: 'init', session_id: 'e2e' });
  say({ type: 'assistant', message: { content: [{ type: 'text', text: 'E2E-ECHO: ' + text }] } });
  say({ type: 'result', subtype: 'success', is_error: false, result: 'E2E-ECHO: ' + text });
};
if (!live) { answer(args[args.length - 1]); process.exit(0); }
let buf = '';
process.stdin.on('data', (d) => {
  buf += d;
  let i;
  while ((i = buf.indexOf('\\n')) >= 0) {
    const line = buf.slice(0, i); buf = buf.slice(i + 1);
    let m; try { m = JSON.parse(line); } catch { continue; }
    if (m.type !== 'user') continue;
    const c = m.message && m.message.content;
    answer(typeof c === 'string' ? c : (c || []).map((p) => p.text || '').join(''));
  }
});
process.stdin.on('end', () => process.exit(0));
`,
);
writeFileSync(join(bin, 'claude.cmd'), '@ECHO off\r\nSET "dp0=%~dp0"\r\n"node" "%dp0%\\claude.js" %*\r\n');

const env = { ...process.env, CREW_HOME: home, Path: `${bin};${process.env.Path ?? process.env.PATH}`, GITHUB_ACTIONS: 'true' };

const add = spawnSync(crew, ['agent', 'add', '--cli', 'claude', '--name', 'E2E'], { env, encoding: 'utf8' });
log('agent add:', add.status, add.stdout.trim(), add.stderr.trim());
if (add.status !== 0) process.exit(1);

// Diagnosis only: the app on its own with WebView2's debug port asked for in different ways, to see
// which one the app honours (the driver below relies on the same thing).
{
  const reg = (args) => spawnSync('pwsh', ['-NoProfile', '-Command', args], { encoding: 'utf8' });
  const variants = [
    { name: 'env var', extra: {}, setup: '' },
    { name: 'env var + own user data folder', extra: { WEBVIEW2_USER_DATA_FOLDER: join(home, 'wv2') }, setup: '' },
    { name: 'HKLM policy', extra: {}, setup: "New-Item -Force 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments' | Out-Null; New-ItemProperty -Force -Path 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments' -Name 'crew.exe' -Value '--remote-debugging-port=9222' | Out-Null" },
  ];
  for (const v of variants) {
    if (v.setup) log('setup', v.name, reg(v.setup).stderr);
    const app = spawn(crew, [], { env: { ...env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9222', ...v.extra }, stdio: 'ignore' });
    await new Promise((r) => setTimeout(r, 15000));
    let port = 'closed';
    try { port = (await (await fetch('http://127.0.0.1:9222/json/version')).text()).slice(0, 120); } catch (e) { port = 'closed'; }
    const ps = reg("Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | Select-Object -First 1 -ExpandProperty CommandLine | ForEach-Object { ($_ -split ' --') | Where-Object { $_ -match 'remote-debugging|disable-features' } }");
    log(`diagnosis [${v.name}] app pid ${app.pid} | debug port: ${port} | webview args: ${ps.stdout.trim().replace(/\s+/g, ' ')}`);
    spawnSync('taskkill', ['/F', '/IM', 'msedgewebview2.exe', '/T'], { stdio: 'ignore' });
    spawnSync('taskkill', ['/F', '/PID', String(app.pid), '/T'], { stdio: 'ignore' });
    await new Promise((r) => setTimeout(r, 3000));
  }
  reg("Remove-Item -Force -Recurse 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2' -ErrorAction SilentlyContinue");
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const driver = spawn(driverArg, ['--native-driver', resolve(edgeArg)], { env, stdio: 'inherit' });
const BASE = 'http://127.0.0.1:4444';
let sid = null;

async function wd(method, path, body) {
  const res = await fetch(BASE + path, {
    method,
    headers: { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const json = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(`${method} ${path}: ${res.status} ${JSON.stringify(json)}`);
  return json.value;
}
const exec = (script, ...args) => wd('POST', `/session/${sid}/execute/sync`, { script, args });
async function until(what, fn, ms = 60000) {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    try {
      const v = await fn();
      if (v) return v;
    } catch (e) { last = e; }
    await sleep(500);
  }
  throw new Error(`timed out: ${what}${last ? ` (${last.message})` : ''}`);
}
async function shot(name) {
  try {
    const png = await wd('GET', `/session/${sid}/screenshot`);
    writeFileSync(join(outDir, `${name}.png`), Buffer.from(png, 'base64'));
  } catch (e) { log('screenshot failed:', e.message); }
}

let failed = false;
try {
  await until('tauri-driver answers', async () => (await fetch(`${BASE}/status`)).ok, 30000);
  const created = await fetch(`${BASE}/session`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ capabilities: { alwaysMatch: { browserName: 'wry', 'tauri:options': { application: crew } } } }),
  }).then((r) => r.json());
  if (!created.value || !created.value.sessionId) throw new Error('no session: ' + JSON.stringify(created));
  sid = created.value.sessionId;
  log('1 window opened, session', sid);

  // The window's page is Crew's UI (title from tauri.windows.conf.json).
  await until('window title is Crew', async () => (await wd('GET', `/session/${sid}/title`)) === 'Crew', 60000);
  log('2 title is Crew');

  // The composer shows once the UI has loaded and the daemon answered.
  await until('the composer is on screen', () => exec(`return !!document.querySelector('.composer-input')`), 90000);
  log('3 UI loaded');

  // The bot is listed; open it if it is not already the open chat.
  await until('the E2E bot is listed', () => exec(`return document.body.innerText.includes('E2E')`), 60000);
  log('4 daemon answered: the bot is listed');
  await exec(`
    const el = [...document.querySelectorAll('*')].find((e) => e.children.length === 0 && e.textContent.trim() === 'E2E' && e.closest('aside, nav, .sidebar, [class*=side]'));
    if (el) el.click();
  `);

  const token = `ping-${Date.now()}`;
  await until('the send button turns on after typing', async () => {
    const [input] = [await wd('POST', `/session/${sid}/element`, { using: 'css selector', value: '.composer-input' })];
    const id = Object.values(input)[0];
    await wd('POST', `/session/${sid}/element/${id}/click`, {});
    await wd('POST', `/session/${sid}/element/${id}/value`, { text: token });
    return exec(`const b = document.querySelector('.composer button[type=submit]'); return b && !b.disabled`);
  }, 30000);
  await exec(`document.querySelector('.composer button[type=submit]').click()`);
  log('5 sent', token);

  await until('the bot answer is on screen', () => exec(`return document.body.innerText.includes(arguments[0])`, 'E2E-ECHO: ' + token), 90000);
  log('6 the answer is on screen');
  await shot('ok');
} catch (e) {
  failed = true;
  log('FAILED:', e.message);
  await shot('failed');
  if (sid) {
    try {
      const html = await exec(`return document.body.innerText.slice(0, 4000)`);
      writeFileSync(join(outDir, 'failed-body.txt'), String(html));
      log('--- window text ---\n' + html);
    } catch {}
  }
} finally {
  if (sid) await wd('DELETE', `/session/${sid}`).catch(() => {});
  driver.kill();
  spawnSync(crew, ['stop'], { env, stdio: 'inherit' });
  spawnSync('taskkill', ['/F', '/IM', 'crew.exe', '/T'], { stdio: 'ignore' });
  // The daemon log is where a failed start shows.
  const { readdirSync, readFileSync } = await import('node:fs');
  for (const f of readdirSync(home).filter((n) => n.endsWith('.log'))) {
    log(`--- ${f}`);
    console.log(readFileSync(join(home, f), 'utf8').split('\n').slice(-80).join('\n'));
  }
}
process.exit(failed ? 1 : 0);
