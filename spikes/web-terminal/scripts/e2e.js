// Spike S1.3 end to end: page -> wasm client -> gateway -> bash, and back.
const { chromium } = require('playwright');
const fs = require('fs');
const [,, token, outDir] = process.argv;
(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 820, height: 620 } });
  const logs = [];
  page.on('console', (m) => logs.push(m.text()));
  page.on('pageerror', (e) => logs.push('PAGEERROR ' + e.message));
  await page.goto(`http://127.0.0.1:8080/index.html#token=${token}`);
  await page.waitForTimeout(4000);
  await page.click('canvas', { position: { x: 400, y: 300 } });
  // Type keys one by one (each key's echo time is measured by the client).
  await page.keyboard.type('echo pd-web-$((6*7)) && uname -s', { delay: 60 });
  await page.keyboard.press('Enter');
  await page.waitForTimeout(800);
  await page.keyboard.type('printf "\\033[1;32mgreen\\033[0m \\033[44mblue bg\\033[0m\\n"', { delay: 30 });
  await page.keyboard.press('Enter');
  await page.waitForTimeout(800);
  await page.keyboard.type('ls --color=always /', { delay: 30 });
  await page.keyboard.press('Enter');
  await page.waitForTimeout(1500);
  await page.screenshot({ path: `${outDir}/s1.3-web-terminal.png` });
  const rtts = logs.filter((l) => l.startsWith('pd-gw rtt')).map((l) => parseFloat(l.split(' ')[2]));
  rtts.sort((a, b) => a - b);
  const q = (p) => rtts[Math.min(rtts.length - 1, Math.round((rtts.length - 1) * p))];
  console.log(JSON.stringify({ samples: rtts.length, p50: q(0.5), p95: q(0.95), max: rtts[rtts.length - 1] }));
  console.log(logs.filter((l) => !l.startsWith('pd-gw rtt')).slice(0, 20).join('\n'));
  // A page from another origin cannot use the gateway, even with the token:
  // http://localhost:8080 is a different origin from http://127.0.0.1:8080.
  const evil = await browser.newPage();
  await evil.goto('http://localhost:8080/index.html');
  const verdict = await evil.evaluate((tok) => new Promise((res) => {
    const ws = new WebSocket('ws://127.0.0.1:7681');
    ws.onopen = () => { ws.send(JSON.stringify({ type: 'auth', token: tok })); res('OPENED (bad)'); };
    setTimeout(() => res('no answer'), 5000);
    ws.onerror = () => res('refused');
    ws.onclose = (e) => res('closed ' + e.code);
  }), token);
  console.log('cross-origin page: ' + verdict);
  await browser.close();
})();
