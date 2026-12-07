// Web terminal end to end: web app -> pd-gateway -> bash, and back.
// Usage: node terminal-e2e.js <token> <out dir>   (see terminal-e2e.sh)
const { chromium } = require('playwright');
const [,, token, outDir] = process.argv;

function check(ok, what) {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${what}`);
  if (!ok) process.exitCode = 1;
}

(async () => {
  const browser = await chromium.launch();
  // 960 px wide: the navigation drawer and two workspace panes.
  const page = await browser.newPage({ viewport: { width: 960, height: 760 } });
  const logs = [];
  page.on('console', (m) => logs.push(m.text()));
  page.on('pageerror', (e) => logs.push('PAGEERROR ' + e.message));
  await page.goto(`http://127.0.0.1:8080/index.html#token=${token}&gw=ws://127.0.0.1:7681`);
  await page.waitForTimeout(5000);
  check(!page.url().includes('token'), `the token is removed from the address bar (${page.url()})`);

  // Terminal in the drawer (under Add, Home, Projects and Chat), then click
  // into the terminal pane.
  await page.mouse.click(86, 316);
  await page.waitForTimeout(1000);
  await page.mouse.click(770, 400);
  await page.keyboard.type('echo pd-web-$((6*7))', { delay: 40 });
  await page.keyboard.press('Enter');
  await page.waitForTimeout(800);
  await page.keyboard.type('printf "\\033[1;32mgreen\\033[0m \\033[44mblue bg\\033[0m\\n"; tput cols; tput lines', { delay: 20 });
  await page.keyboard.press('Enter');
  await page.waitForTimeout(800);
  // A flood: 2 MB through the terminal. The gateway sends at most a window
  // ahead of the browser's acknowledgements, so this finishes (and the shell
  // reads `exit`) only if acknowledgements flow.
  await page.keyboard.type('yes pd-flood | head -c 2000000; exit 7', { delay: 20 });
  await page.keyboard.press('Enter');
  for (let i = 0; i < 60 && !logs.some((l) => l.includes('pd::gateway session ended')); i++) {
    await page.waitForTimeout(500);
  }
  // Enter reconnects: a new shell through the gateway.
  await page.keyboard.press('Enter');
  await page.waitForTimeout(1500);
  await page.keyboard.type('echo again', { delay: 40 });
  await page.keyboard.press('Enter');
  await page.waitForTimeout(1200);
  await page.screenshot({ path: `${outDir}/stage1.4-web-terminal.png` });

  // Runtimes, from Home's "Your workspace" card: the first visit scans the
  // toolchains, each probe a command run through the gateway (Stage 3.2).
  await page.mouse.click(86, 160);
  await page.waitForTimeout(1000);
  await page.mouse.click(600, 360);
  for (let i = 0; i < 60 && !logs.some((l) => l.includes('toolchains in')); i++) {
    await page.waitForTimeout(500);
  }
  await page.mouse.move(600, 400);
  await page.mouse.wheel(0, 450);
  await page.waitForTimeout(800);
  await page.screenshot({ path: `${outDir}/stage3.2-web-toolchains.png` });
  const scan = logs.find((l) => l.includes('toolchains in'));
  const found = scan && /: (\d+) of (\d+) found/.exec(scan);
  check(found && Number(found[1]) >= 1, `the browser scanned toolchains through the gateway (${scan})`);

  const connects = logs.filter((l) => l.includes('pd::gateway connecting')).length;
  check(connects === 2, `two sessions were opened (${connects})`);
  check(logs.some((l) => l.includes('pd::gateway connected: bash')), 'the gateway welcomed the client');
  check(logs.some((l) => l.includes('pd::gateway session ended: program ended')), 'the first session ended after the 2 MB flood, when the shell exited');
  check(!logs.some((l) => l.startsWith('PAGEERROR') || l.includes('panicked')), 'no page errors');
  // A wrong token: the gateway closes the connection without a shell.
  const bad = await browser.newPage({ viewport: { width: 960, height: 760 } });
  const badLogs = [];
  bad.on('console', (m) => badLogs.push(m.text()));
  await bad.goto('http://127.0.0.1:8080/index.html#token=wrong&gw=ws://127.0.0.1:7681');
  await bad.waitForTimeout(8000);
  const refused = badLogs.find((l) => l.includes('pd::gateway session ended'));
  check(refused !== undefined && refused.includes('authentication required'), `a wrong token is refused (${refused})`);
  require('fs').writeFileSync(`${outDir}/browser.log`, logs.join('\n') + '\n');
  await browser.close();
})();
