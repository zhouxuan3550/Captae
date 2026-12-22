// 在真的 Chrome 里装上 Captae 插件，走 EX1、EX2、EX5。插件的部件在封闭的 Shadow DOM 里，用 CDP 的 DOM.getDocument（pierce）看，点击用 puppeteer 的鼠标
import puppeteer from 'puppeteer-core';
import fs from 'node:fs';
const [EXT, CHROME, OUT] = process.argv.slice(2), res = [], sleep = ms => new Promise(r => setTimeout(r, ms));
const ok = (no, name, pass, info = '') => { res.push({ no, name, ok: pass, info: typeof info === 'string' ? info : JSON.stringify(info) }); fs.writeFileSync(OUT + '/ext.json', JSON.stringify(res)); console.log(pass ? '✓' : pass === null ? '—' : '✗✗', no, name, info); };
fs.writeFileSync(OUT + '/ext.json', '[]');
const b = await puppeteer.launch({ executablePath: CHROME, headless: false, pipe: true, enableExtensions: [EXT], defaultViewport: null, args: ['--no-first-run', '--window-size=1500,950', '--window-position=0,0', '--lang=en-US'] });
const sw = await b.waitForTarget(t => t.type() === 'service_worker' && t.url().startsWith('chrome-extension://'), { timeout: 20000 }).catch(() => null);
const ID = sw && new URL(sw.url()).host; ok('EX0', '插件装进了 Chrome', !!ID, { id: ID, chrome: await b.version() });
const shot = (p, n) => p.screenshot({ path: `${OUT}/${n}.png` }).catch(e => console.log('截图没成', n, e.message));
/** 插件放在网页里的东西：每个 captae-* 外壳里的元素（标签、类名、文字、位置） */
async function parts(p) {
  const c = p.__c ||= await p.createCDPSession(); const { root } = await c.send('DOM.getDocument', { depth: -1, pierce: true }); const out = [];
  const txt = n => n.nodeType === 3 ? n.nodeValue : ['STYLE', 'SCRIPT'].includes(n.nodeName) ? '' : [...(n.children || []), ...(n.shadowRoots || [])].map(txt).join(' ');
  const walk = (n, inside) => { const at = Object.fromEntries((n.attributes || []).reduce((a, v, i, l) => (i % 2 ? a : [...a, [v, l[i + 1]]]), [])), here = n.nodeName.startsWith('CAPTAE-') ? n.nodeName : inside;
    if (here && n.nodeType === 1 && n.nodeName !== 'STYLE') out.push({ host: here, tag: n.nodeName, cls: at.class || '', label: at['aria-label'] || at.title || '', text: txt(n).replace(/\s+/g, ' ').trim(), id: n.backendNodeId });
    for (const k of [...(n.children || []), ...(n.shadowRoots || []), ...(n.contentDocument ? [n.contentDocument] : [])]) walk(k, here); };
  walk(root, ''); return out;
}
async function box(p, x) { try { const { quads } = await p.__c.send('DOM.getContentQuads', { backendNodeId: x.id }); const q = quads[0]; return q && q[2] - q[0] > 1 ? { x: (q[0] + q[4]) / 2, y: (q[1] + q[5]) / 2, w: q[2] - q[0], h: q[5] - q[1] } : null; } catch { return null; } }
async function click(p, f) { for (const x of (await parts(p)).filter(f)) { const r = await box(p, x); if (r) { await p.mouse.move(r.x, r.y, { steps: 5 }); await sleep(120); await p.mouse.click(r.x, r.y); return x; } } return null; }
const say = async p => (await parts(p)).filter(x => x.tag === 'CAPTAE-UI').map(x => x.text).join(' / ').slice(0, 700);
const T = async (no, f) => { try { await f(); } catch (e) { ok(no, '脚本走到一半出错', false, String(e.stack || e).slice(0, 500)); } };

await T('EX5', async () => {
  const p = await b.newPage(); await p.goto('http://127.0.0.1:18834/button.html'); await sleep(1500); await p.mouse.move(300, 250); await p.mouse.move(330, 270, { steps: 6 }); await sleep(900); await shot(p, 'EX5-按钮');
  const hit = await click(p, x => x.host === 'CAPTAE-UI' && x.tag === 'BUTTON' && /download/i.test(x.label + x.text)); await sleep(2500); await shot(p, 'EX5-菜单');
  let s = await say(p); if (!/private network|this machine/i.test(s)) { await click(p, x => x.tag === 'BUTTON' && /mp4|original|best|\d+p/i.test(x.text) && x.id !== hit?.id); await sleep(3500); s = await say(p); }
  await shot(p, 'EX5'); ok('EX5', '网页上的内网地址：插件不给下，写明原因', !!hit && /private network|this machine/i.test(s), { 点了: hit && (hit.label || hit.text), 写的: s }); await p.close();
});
await T('EX1', async () => {
  const p = await b.newPage(); const look = () => p.evaluate(() => { const h = document.querySelector('#biliMainHeader, .bili-header, #bili-header-container'), r = h && h.getBoundingClientRect(), logo = h && [...h.querySelectorAll('a, svg, input')].filter(e => e.getBoundingClientRect().width > 8).length;
    return { title: document.title, header: r && [Math.round(r.width), Math.round(r.height)], parts: logo, nb: [...document.querySelectorAll('captae-nb')].map(e => ({ in: e.parentElement.className.slice(0, 60), last: e === e.parentElement.lastElementChild, w: Math.round(e.getBoundingClientRect().width) })), text: document.body.innerText.slice(0, 160) }; });
  let bad = null;
  for (let i = 0; i < 3; i++) {
    const r = i ? await p.reload({ waitUntil: 'domcontentloaded', timeout: 60000 }) : await p.goto('https://www.bilibili.com/video/av89614130', { waitUntil: 'domcontentloaded', timeout: 60000 }); await sleep(i ? 11000 : 15000); const s = await look(); await shot(p, `EX1-${i + 1}`);
    if (!s.header || (r && r.status() >= 400)) { bad = [r && r.status(), s]; break; }
    const dock = (await parts(p)).filter(x => x.host === 'CAPTAE-UI' && /cx-bar/.test(x.cls)); let seen = 0; for (const d of dock) if (await box(p, d)) seen++;
    ok('EX1', `B 站第 ${i + 1} 次打开：页头在，操作栏里有一个 Captae 按钮，播放器上没有浮动按钮组`, s.header[1] > 40 && s.parts >= 5 && s.nb.length === 1 && s.nb[0].w > 10 && !seen, { ...s, 浮动按钮组: seen });
  }
  if (bad) return ok('EX1', 'B 站视频页（这台机器的网络打不开）', null, bad);
  const e = await b.newPage(); await e.goto('chrome://extensions'); await sleep(1500);
  const how = await e.evaluate(async id => { const m = document.querySelector('extensions-manager').shadowRoot, dev = m.querySelector('extensions-toolbar').shadowRoot.querySelector('#devMode'); if (!dev.checked) { dev.click(); await new Promise(r => setTimeout(r, 800)); }
    const card = m.querySelector('extensions-item-list').shadowRoot.getElementById(id), btn = card && card.shadowRoot.querySelector('#dev-reload-button'); if (btn) { btn.click(); return '点了卡片上的刷新按钮'; } await chrome.developerPrivate.reload(id, { failQuietly: true }); return '用 developerPrivate.reload'; }, ID);
  await sleep(700); await shot(e, 'EX1-插件页'); await p.bringToFront(); let t = 0, n = -1; for (; t <= 5000; t += 250) { n = await p.evaluate(() => document.querySelectorAll('captae-nb, captae-ui').length); if (!n) break; await sleep(250); }
  await shot(p, 'EX1-重载后'); ok('EX1', '重新加载插件后，网页里那个旧按钮 5 秒内自己收走', n === 0, { 怎么重载的: how, 毫秒: t, 还剩: n });
  await p.reload({ waitUntil: 'domcontentloaded' }); await sleep(11000); const s = await look(); await shot(p, 'EX1-刷新网页'); ok('EX1', '刷新网页，按钮又出来', s.nb.length === 1, s.nb); await e.close(); await p.close();
});
await T('EX2', async () => {
  const p = await b.newPage(); const c = await p.createCDPSession(); await c.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: OUT, eventsEnabled: true }).catch(() => 0);
  await p.setViewport({ width: 1400, height: 1300 }); /* 没登录时 X 从底下升起一块透明层，窗口矮了会盖住帖子的按钮那一排 */ await p.goto('https://x.com/Spectromachina/status/2126513834110128330', { waitUntil: 'domcontentloaded', timeout: 60000 }); await sleep(12000); await shot(p, 'EX2-帖子'); const n = await p.evaluate(() => document.querySelectorAll('article captae-nb').length);
  if (!n) return ok('EX2', 'X 图片帖（没登录看不到，或者没有按钮）', (await p.evaluate(() => document.querySelectorAll('article').length)) ? false : null, await p.evaluate(() => document.body.innerText.slice(0, 300)));
  await click(p, x => x.host === 'CAPTAE-NB' && x.tag === 'BUTTON'); await sleep(2500); await shot(p, 'EX2-菜单'); console.log('菜单', await say(p));
  const go = await click(p, x => x.host === 'CAPTAE-UI' && x.tag === 'BUTTON' && /(2 (images|photos|pictures))|all|download 2/i.test(x.text + x.label)); let s = ''; for (let i = 0; i < 40; i++) { await sleep(500); s = await say(p); if (/saved|done|downloaded|complete/i.test(s)) break; }
  await shot(p, 'EX2-下完'); const f = fs.readdirSync(OUT).filter(x => /\.(zip|jpe?g|png|webp|crdownload)$/i.test(x) && !/^EX|^V/.test(x)); ok('EX2', 'X 图片帖：两张图存下来，完成卡片上没有单独一行「null」', /saved|done|downloaded|complete/i.test(s) && !/\bnull\b/.test(s), { 点了: go && (go.text || go.label), 卡片: s, 文件: f });
});
await b.close();
