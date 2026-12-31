// Developer tool. Bake a trusted local tosu v2 HUD into a passive skin layer.
// Neither the renderer nor the resulting layer needs a browser or tosu server.
const fs = require('node:fs/promises');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { PNG } = require('pngjs');

const viewport = { width: 1920, height: 1080 };
const hits = ['geki', '300', 'katu', '100', '50', '0'];
const origin = 'http://127.0.0.1:24050';

// Fulfil requests only from the selected overlay. No access to the running
// server, other folders, remote content, or the user's normal browser profile.
async function loadOverlay(page, root) {
  await page.context().route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    try {
      const file = await fs.realpath(path.resolve(root, decodeURIComponent(url.pathname.slice(1))));
      const rel = path.relative(root, file);
      if (path.isAbsolute(rel) || rel.startsWith('..')) return route.abort();
      await route.fulfill({ path: file });
    } catch {
      await route.fulfill({ status: 404 });
    }
  });

  const sockets = new Set();
  await page.context().routeWebSocket(/.*/, socket => {
    const url = new URL(socket.url());
    if (url.protocol !== 'ws:' || !['127.0.0.1:24050', 'localhost:24050'].includes(url.host) ||
        !['/websocket/v2', '/websocket/v2/precise'].includes(url.pathname)) return socket.close();
    sockets.add(socket);
    socket.onClose(() => sockets.delete(socket));
  });
  await page.goto(origin + '/index.html');
  const mode = { name: 'mania', number: 3 };
  let mask = 0, digit = 0;
  function send() {
    const clock = { active: true, paused: false, isReplay: true, songTime: 5000, rate: 1, maniaReplayMask: mask };
    const data = {
      state: { number: 2, name: 'playing' },
      game: { paused: false, focused: true, watchingReplay: true, playSessionId: 'hud:1:1' },
      beatmap: { mode, stats: { cs: { converted: 4, original: 4 } }, time: { live: 5000, firstObject: 1000 } },
      play: { mode, accuracy: digit, mods: { rate: 1, number: 0, array: [] },
        hits: Object.fromEntries(hits.map(name => [name, digit])) },
    };
    for (const socket of sockets) {
      const precise = new URL(socket.url()).pathname.endsWith('/precise');
      socket.send(JSON.stringify(precise ? { clock, sessionId: 'hud:1:1', historyEpoch: 1 } : data));
    }
  }
  // Some overlays release stale input if the precise heartbeat is lost.
  const timer = setInterval(send, 25);
  return {
    stop: () => clearInterval(timer),
    async set(keys, value) {
      mask = keys;
      digit = value;
      send();
      await page.evaluate(async () => {
        await document.fonts.ready;
        for (let i = 0; i < 4; i++) await new Promise(requestAnimationFrame);
        await Promise.all(Array.from(document.images, img => img.decode().catch(() => {})));
      });
      if (!sockets.size) throw Error('No tosu v2 WebSocket client found');
    },
  };
}

// Leave a transparent gutter between rectangles for bilinear filtering.
function atlas() {
  const image = new PNG({ width: 4096, height: 4096, fill: true });
  let x = 1, y = 1, row = 0, used = 0;
  return {
    add(pm, allowEmpty = false) {
      if (!allowEmpty && !pm.data.some((v, i) => i % 4 === 3 && v)) throw Error('Empty HUD sprite');
      const { width: w, height: h } = pm;
      if (x + w >= image.width) { x = 1; y += row + 2; row = 0; }
      if (y + h >= image.height) throw Error('HUD exceeds 4096² atlas, reduce the key rectangle');
      PNG.bitblt(pm, image, 0, 0, w, h, x, y);
      const rect = [x, y, w, h];
      x += w + 2;
      used = Math.max(used, x - 1);
      row = Math.max(row, h);
      return rect;
    },
    encode() {
      const cropped = new PNG({ width: used, height: y + row + 1 });
      PNG.bitblt(image, cropped, 0, 0, cropped.width, cropped.height, 0, 0);
      return PNG.sync.write(cropped);
    },
  };
}

async function bake(page, feed, profile) {
  const sheet = atlas();
  const { keyRect, accuracy, counts, meter, hideCombo, hideLeaderboard } = profile;
  const fields = [];
  if (accuracy) fields.push(['play.accuracy', accuracy]);
  if (counts) {
    for (const key of hits) {
      if (counts[key]) fields.push(['play.hits.' + key, counts[key]]);
    }
  }
  if (!fields.length && !keyRect) throw Error('Select at least one dynamic element');
  const capture = async clip => PNG.sync.read(await page.screenshot({ clip, omitBackground: true }));
  await feed.set(0, 0);
  const selectors = fields.map(([, selector]) => selector);
  const hidden = selectors.length && await page.addStyleTag({
    content: selectors.map(s => s + ' {opacity:0!important}').join('\n'),
  });
  const background = await capture();
  let keys;
  if (keyRect) {
    const [x, y, width, height] = keyRect;
    if (keyRect.length !== 4 || !keyRect.every(Number.isInteger) || x < 0 || y < 0 || width <= 0 || height <= 0 ||
        x + width > viewport.width || y + height > viewport.height) throw Error('Invalid keyRect');
    for (let i = y; i < y + height; i++) {
      const pos = 4 * (i * background.width + x);
      background.data.fill(0, pos, pos + width * 4);
    }
    keys = { at: [x, y], masks: [] };
    const unique = new Set();
    for (let mask = 0; mask < 16; mask++) {
      await feed.set(mask, 0);
      const pm = await capture({ x, y, width, height });
      unique.add(require('node:crypto').createHash('sha256').update(pm.data).digest('hex'));
      keys.masks.push(sheet.add(pm));
    }
    if (unique.size !== 16) throw Error('Expected 16 distinct key sprites. Check keyRect and clock.maniaReplayMask support.');
  }
  if (hidden) await hidden.evaluate(el => el.remove());
  const numbers = [];
  // Extract single digits from the overlay's own text or image font.
  for (const [field, selector] of fields) {
    const acc = field === 'play.accuracy';
    const target = page.locator(selector);
    await target.waitFor({ state: 'visible', timeout: 2500 });
    const style = await page.addStyleTag({
      content: '* {visibility:hidden!important} ' + selector + ', ' + selector + ' * {visibility:visible!important}',
    });
    const glyphs = [];
    let at;
    for (let digit = 0; digit < 10; digit++) {
      await feed.set(0, digit);
      const info = await target.evaluate((node, digit) => {
        const box = node.getBoundingClientRect();
        function glyph(index) {
          if (node.children.length) return node.children[index].getBoundingClientRect().toJSON();
          const range = document.createRange();
          range.setStart(node.firstChild, index);
          range.setEnd(node.firstChild, index + 1);
          return range.getBoundingClientRect().toJSON();
        }
        const text = node.children.length ? node.children[0].alt : node.textContent.trim();
        if (!text.startsWith(String(digit))) throw Error('Counter did not respond to play data');
        return { x: box.x + box.width / 2, right: box.right, rect: glyph(0) };
      }, digit);
      const { rect } = info;
      const clip = r => ({ x: Math.round(r.x), y: Math.round(r.y),
        width: Math.round(r.width), height: Math.round(r.height) });
      at = [Math.round(acc ? info.x : info.right), Math.round(rect.y)];
      glyphs.push(sheet.add(await capture(clip(rect))));
      if (acc && digit === 9) {
        const dot = await target.evaluate(node => {
          if (node.children.length) return node.children[1].getBoundingClientRect().toJSON();
          const r = document.createRange();
          r.setStart(node.firstChild, 1); r.setEnd(node.firstChild, 2);
          return r.getBoundingClientRect().toJSON();
        });
        glyphs.push(sheet.add(await capture(clip(dot))));
      }
    }
    if (!acc) glyphs.push(glyphs[0]);
    await style.evaluate(el => el.remove());
    numbers.push({ field, at, glyphs });
  }
  const layout = { version: 1, background: sheet.add(background, true), keys, numbers, meter, hideCombo, hideLeaderboard };
  return { layout, png: sheet.encode() };
}

async function main([directory, config, output]) {
  if (!output) throw Error('Usage: node pack.cjs <trusted overlay directory> <profile.json> <new skin folder>');
  const profile = JSON.parse(await fs.readFile(config, 'utf8'));
  const root = await fs.realpath(directory);
  const browser = await chromium.launch({ channel: 'msedge', chromiumSandbox: true });
  try {
    const page = await browser.newPage({ viewport, serviceWorkers: 'block', acceptDownloads: false });
    const feed = await loadOverlay(page, root);
    try {
      const { layout, png } = await bake(page, feed, profile);
      if (png.length > 16 * 1024 * 1024) throw Error('HUD atlas exceeds 16 MiB');
      if (Buffer.byteLength(JSON.stringify(layout)) > 32768) throw Error('HUD layout exceeds 32 KiB');
      await fs.mkdir(output);
      await fs.writeFile(path.join(output, 'tosu-hud.png'), png);
      await fs.writeFile(path.join(output, 'tosu-hud.json'), JSON.stringify(layout));
      await fs.writeFile(path.join(output, 'skin.ini'), '[General]\nName: tosu HUD\nVersion: latest\n');
      console.log('Created skin layer:', output);
    } finally { feed.stop(); }
  } finally { await browser.close(); }
}
main(process.argv.slice(2)).catch(e => { console.error(e); process.exitCode = 1; });
