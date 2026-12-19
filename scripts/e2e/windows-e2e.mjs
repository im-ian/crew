// Windows 러너에서 앱을 실제로 띄워 보는 E2E 스모크.
//   node scripts/e2e/windows-e2e.mjs <crew.exe>
// 창이 뜨고 → 데몬이 붙고 → 가짜 claude 봇에 메시지를 보내 → 답이 화면에 나오는 것까지.
// CREW_HOME을 임시 폴더로 격리한다.
//
// tauri-driver는 쓰지 않는다. msedgedriver는 WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS 환경변수로
// 앱의 WebView2에 디버그 포트를 열게 하는데, 이 앱은 WebView2 인자를 코드에서 정해 두어 그 환경변수가
// 먹지 않는다(러너에서 확인: 세션이 DevToolsActivePort를 못 찾음). 같은 인자를 주는 레지스트리 정책
// (HKLM\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments)은 먹어서, 그걸로 연
// 디버그 포트에 Chrome DevTools Protocol로 직접 붙는다. 정책은 끝나면 지운다(러너 관리자 권한 전제).
import { spawn, spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, mkdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const [crewArg] = process.argv.slice(2);
if (!crewArg) {
  console.error('usage: windows-e2e.mjs <crew.exe>');
  process.exit(2);
}
const crew = resolve(crewArg);
const outDir = process.env.E2E_OUT || mkdtempSync(join(tmpdir(), 'crew-e2e-out-'));
mkdirSync(outDir, { recursive: true });
const home = mkdtempSync(join(tmpdir(), 'crew-e2e-home-'));
const bin = mkdtempSync(join(tmpdir(), 'crew-e2e-bin-'));
const log = (...a) => console.log('[e2e]', ...a);

// A stand-in claude, shaped as npm shapes one (claude.cmd -> node claude.js). It answers each
// stream-json user line with "E2E-ECHO: ping-<n>" (the ping in the message; Crew puts notes before it).
writeFileSync(
  join(bin, 'claude.js'),
  `const args = process.argv.slice(2);
const live = args.includes('--input-format');
const say = (o) => process.stdout.write(JSON.stringify(o) + '\\n');
const answer = (full) => {
  const text = (String(full).match(/ping-\\d+/) || ['(no ping)'])[0];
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

// A runner has no explorer.exe: this node stands in for the user's shell, so the daemon takes
// `crew stop` from it as the user's terminal (see caller_windows::trusted_shell). Without it the
// stop was refused as a process under no shell.
const env = {
  ...process.env,
  CREW_HOME: home,
  Path: `${bin};${process.env.Path ?? process.env.PATH}`,
  GITHUB_ACTIONS: 'true',
  CREW_TRUSTED_SHELL: process.execPath,
};

const add = spawnSync(crew, ['agent', 'add', '--cli', 'claude', '--name', 'E2E'], { env, encoding: 'utf8' });
log('agent add:', add.status, add.stdout.trim(), add.stderr.trim());
if (add.status !== 0) process.exit(1);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const pwsh = (cmd) => spawnSync('pwsh', ['-NoProfile', '-Command', cmd], { encoding: 'utf8' });
const POLICY = 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments';
const PORT = 9222;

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

let app = null;
let ws = null;
let nextId = 1;
const pending = new Map();
function cdp(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = nextId++;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
}
// Runs `expr` in the page and returns its value (promises are awaited).
async function page(expr) {
  const r = await cdp('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) throw new Error('page error: ' + (r.exceptionDetails.exception?.description || r.exceptionDetails.text));
  return r.result.value;
}
async function shot(name) {
  try {
    const r = await cdp('Page.captureScreenshot', { format: 'png' });
    writeFileSync(join(outDir, `${name}.png`), Buffer.from(r.data, 'base64'));
  } catch (e) { log('screenshot failed:', e.message); }
}

let failed = false;
try {
  pwsh(`New-Item -Force '${POLICY}' | Out-Null; New-ItemProperty -Force -Path '${POLICY}' -Name 'crew.exe' -Value '--remote-debugging-port=${PORT}' | Out-Null`);
  app = spawn(crew, [], { env, stdio: 'ignore' });
  log('1 app started, pid', app.pid);

  // The window exists and is titled Crew (tauri.windows.conf.json).
  await until('a window titled Crew', () => pwsh("(Get-Process crew | Where-Object { $_.MainWindowTitle -eq 'Crew' } | Measure-Object).Count").stdout.trim() !== '0', 60000);
  log('2 window titled Crew is open');

  const target = await until('the page is debuggable', async () => {
    const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
    return list.find((t) => t.type === 'page' && t.webSocketDebuggerUrl);
  }, 60000);
  ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((res, rej) => { ws.onopen = res; ws.onerror = () => rej(new Error('websocket failed')); });
  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    const p = m.id && pending.get(m.id);
    if (p) { pending.delete(m.id); m.error ? p.reject(new Error(m.error.message)) : p.resolve(m.result); }
  };
  log('3 attached to the page', target.url);

  // The composer shows once the UI has loaded.
  await until('the composer is on screen', () => page(`!!document.querySelector('.composer-input')`), 90000);
  log('4 UI loaded');

  // The daemon answers: the bot made by `agent add` is in the list.
  await until('the E2E bot is listed', () => page(`document.body.innerText.includes('E2E')`), 60000);
  log('5 daemon answered: the bot is listed');
  await page(`(() => {
    const el = [...document.querySelectorAll('*')].find((e) => e.children.length === 0 && e.textContent.trim() === 'E2E' && !e.closest('.composer'));
    if (el) el.click();
  })()`);

  const token = `ping-${Date.now()}`;
  await until('the send button turns on after typing', async () => {
    await page(`(() => { const el = document.querySelector('.composer-input'); el.focus(); })()`);
    await cdp('Input.insertText', { text: token });
    return page(`(() => { const b = document.querySelector('.composer button[type=submit]'); return !!b && !b.disabled; })()`);
  }, 30000);
  await page(`document.querySelector('.composer button[type=submit]').click()`);
  log('6 sent', token);

  await until('the bot answer is on screen', () => page(`document.body.innerText.includes(${JSON.stringify('E2E-ECHO: ' + token)})`), 90000);
  log('7 the answer is on screen');
  await shot('ok');
} catch (e) {
  failed = true;
  log('FAILED:', e.message);
  if (ws) {
    await shot('failed');
    try {
      const text = await page(`document.body.innerText.slice(0, 4000)`);
      writeFileSync(join(outDir, 'failed-body.txt'), String(text));
      log('--- window text ---\n' + text);
    } catch {}
  }
} finally {
  try { ws && ws.close(); } catch {}
  pwsh(`Remove-Item -Force -Recurse 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2' -ErrorAction SilentlyContinue`);
  const stop = spawnSync(crew, ['stop'], { env, stdio: 'inherit' });
  log('crew stop:', stop.status);
  if (stop.status !== 0) failed = true;
  spawnSync('taskkill', ['/F', '/IM', 'crew.exe', '/T'], { stdio: 'ignore' });
  // The daemon log is where a failed start shows.
  const { readdirSync, readFileSync } = await import('node:fs');
  for (const f of readdirSync(home).filter((n) => n.endsWith('.log'))) {
    log(`--- ${f}`);
    const text = readFileSync(join(home, f), 'utf8');
    console.log(text.split('\n').slice(-80).join('\n'));
    // A stop that had to kill the daemon: it did not go down on its own.
    if (/still running after/.test(text)) {
      log('FAILED: crew stop had to kill the daemon');
      failed = true;
    }
  }
}
process.exit(failed ? 1 : 0);
