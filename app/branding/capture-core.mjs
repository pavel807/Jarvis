/**
 * Снимает ядро с живого экрана — так значок приложения остаётся тем же
 * реактором, который рисует интерфейс.
 *
 * Нужен запущенный dev-сервер интерфейса и Playwright с Chromium:
 *   bun run build && bunx serve build -l 1420
 *   node branding/capture-core.mjs
 *
 * Результат: branding/core-raw.png. Дальше его обрабатывает make-icons.py.
 */
import { chromium } from "playwright";
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const BUILD = path.join(HERE, "..", "build");
const PORT = 1420;

const TYPES = {
  ".html": "text/html", ".js": "text/javascript", ".css": "text/css",
  ".png": "image/png", ".svg": "image/svg+xml", ".woff2": "font/woff2",
  ".json": "application/json",
};

const server = http.createServer((req, res) => {
  let p = decodeURIComponent(req.url.split("?")[0]);
  if (p === "/") p = "/index.html";
  const file = path.join(BUILD, p);
  if (!file.startsWith(BUILD) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    res.writeHead(404);
    res.end("not found");
    return;
  }
  res.writeHead(200, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream" });
  fs.createReadStream(file).pipe(res);
});
await new Promise((resolve) => server.listen(PORT, resolve));

const browser = await chromium.launch({ channel: "chromium" });
const ctx = await browser.newContext({ viewport: { width: 1500, height: 1500 }, deviceScaleFactor: 2 });
const page = await ctx.newPage();

// Без оболочки Tauri ядро недоступно, но сам реактор рисуется в браузере —
// достаточно убрать ореол и подписи.
await page.addInitScript(() => {
  localStorage.setItem("jarvis.onboarded.v1", "1");
  sessionStorage.setItem("jarvis.intro", "1");
});

await page.goto(`http://localhost:${PORT}/`, { waitUntil: "networkidle" });
await page.waitForTimeout(1500);
await page.addStyleTag({
  content: ".halo, .stage-chip, .titlebar, .dock { display: none !important; }",
});
await page.waitForTimeout(2500);

await page.locator(".canvas-host").screenshot({ path: path.join(HERE, "core-raw.png") });
console.log("Снято: app/branding/core-raw.png");

await browser.close();
server.close();
