import puppeteer from "puppeteer-core";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
export const SHIM = fs.readFileSync(path.join(here, "shim.js"), "utf8");
export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
export const URL_BASE = "http://127.0.0.1:1420/";
/** 스크린샷을 저장할 폴더(환경 변수 HSM_SHOTS로 바꿀 수 있습니다). */
export const SHOT_DIR = process.env.HSM_SHOTS ?? path.join(os.tmpdir(), "hsm-shots");

let passed = 0;
const failures = [];
export function check(name, condition, detail = "") {
  if (condition) { passed += 1; console.log(`  ok   ${name}`); }
  else { failures.push(name); console.log(`  FAIL ${name}${detail ? `  → ${detail}` : ""}`); }
}
export function summary(label) {
  console.log(`\n${label}: ${passed} passed, ${failures.length} failed`);
  if (failures.length) { console.log(failures.map((f) => ` - ${f}`).join("\n")); }
  return failures.length;
}

export async function launch() {
  return puppeteer.launch({ executablePath: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", headless: true, args: ["--hide-scrollbars", "--disable-gpu", "--no-first-run"] });
}

/** 가짜 Tauri · 에이전트를 심은 새 탭을 만듭니다. 콘솔 오류는 page.__errors에 모읍니다. */
export async function openApp(browser, { width = 1260, height = 820, mock = {}, scheme = "light", query = "", clipboard = true, goDocker = true, init = "" } = {}) {
  // 시험마다 저장소(localStorage)가 따로인 새 브라우저 환경에서 시작합니다(앞 시험이 저장한 "마지막으로 본 Docker 목록" 등이 섞이지 않게).
  const context = await browser.createBrowserContext();
  if (clipboard) { try { await context.overridePermissions("http://127.0.0.1:1420", ["clipboard-read", "clipboard-write", "clipboard-sanitized-write"]); } catch { /* 권한을 못 줘도 진행 */ } }
  const page = await context.newPage();
  const closePage = page.close.bind(page);
  page.close = async (...args) => { await closePage(...args); await context.close().catch(() => undefined); };
  page.__errors = [];
  page.on("pageerror", (error) => page.__errors.push(String(error)));
  page.on("console", (message) => { if (message.type() === "error" && !/Failed to load resource/.test(message.text())) page.__errors.push(message.text()); });
  page.on("response", (response) => { if (response.status() >= 400 && !/favicon\.ico/.test(response.url())) page.__errors.push(`${response.status()} ${response.url()}`); });
  await page.setViewport({ width, height, deviceScaleFactor: 1 });
  await page.emulateMediaFeatures([{ name: "prefers-color-scheme", value: scheme }]);
  await page.evaluateOnNewDocument(`window.__MOCK__ = ${JSON.stringify({ slow: 0.0005, ssh: true, ...mock })};`);
  await page.evaluateOnNewDocument(SHIM);
  if (init) await page.evaluateOnNewDocument(init); // 가짜 서버가 심어진 뒤, 앱이 시작하기 전에 실행할 코드(저장소 채우기 · 네트워크 끊기 등)
  await page.goto(`${URL_BASE}${query}`, { waitUntil: "networkidle0" });
  await sleep(1500);
  if (goDocker) {
    await page.evaluate(() => [...document.querySelectorAll(".nav-item, .rail-item")].find((n) => (n.getAttribute("aria-label") || n.textContent).includes("Docker")).click());
    await sleep(700);
  }
  return page;
}

export const text = (page, selector) => page.$eval(selector, (el) => el.textContent.replace(/\s+/g, " ").trim()).catch(() => null);
export const count = (page, selector) => page.$$eval(selector, (els) => els.length);
export const exists = async (page, selector) => (await count(page, selector)) > 0;
export const calls = (page, cmd) => page.evaluate((name) => (window.__calls || []).filter((c) => c.cmd === name).map((c) => c.args), cmd);

/** 보이는 글자가 text인 요소를 눌러 줍니다(DOM click). */
export async function clickText(page, selector, label, { exact = true } = {}) {
  const ok = await page.evaluate((sel, wanted, isExact) => {
    const el = [...document.querySelectorAll(sel)].find((node) => { const t = (node.getAttribute("aria-label") || node.textContent || "").replace(/\s+/g, " ").trim(); return isExact ? t === wanted : t.includes(wanted); });
    if (!el) return false;
    el.click();
    return true;
  }, selector, label, exact);
  return ok;
}

export async function typeInto(page, selector, value, { clear = true } = {}) {
  await page.focus(selector);
  if (clear) { await page.$eval(selector, (el) => { const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set; setter.call(el, ""); el.dispatchEvent(new Event("input", { bubbles: true })); }); }
  await page.keyboard.type(value, { delay: 5 });
}

export async function waitFor(page, fn, arg, timeout = 5000) {
  const start = Date.now();
  while (Date.now() - start < timeout) {
    const value = await page.evaluate(fn, arg);
    if (value) return value;
    await sleep(60);
  }
  return false;
}

export function shot(name) { fs.mkdirSync(SHOT_DIR, { recursive: true }); return path.join(SHOT_DIR, name); }
