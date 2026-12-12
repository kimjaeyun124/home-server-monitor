import { check, launch, openApp, sleep, summary, text, waitFor } from "./lib.mjs";

const browser = await launch();
try {
  const page = await openApp(browser, { goDocker: false, mock: { control: true, servers: 1 } });
  check("호스트의 가동 시간이 초 단위 표본에서 변환됨", (await text(page, ".overview-host"))?.includes("12일 1시간"));
  const chart = ".metric .chart-plot";
  const plot = await page.$(chart);
  await plot.click();
  const value = await text(page, ".chart-tip");
  await page.mouse.move(0, 0);
  await sleep(2500);
  check("다음 갱신에도 고정 시각과 값이 유지됨", value?.includes("고정") && value === await text(page, ".chart-tip"));
  await plot.focus();
  await page.keyboard.press("ArrowLeft");
  check("왼쪽 방향키로 이전 표본 이동", value !== await text(page, ".chart-tip") && !!await page.$(".chart-tip"));
  await page.keyboard.press("Escape");
  check("Esc로 고정 해제", !(await page.$('.chart-plot[aria-pressed="true"]')));
  await page.keyboard.press("Enter");
  check("Enter로 시점 선택", !!await page.$('.chart-plot[aria-pressed="true"]'));
  await page.click(".add-server");
  const os = 'dialog select[aria-label="OS 유형"]';
  await page.select(os, "ubuntu-desktop");
  await page.select('dialog select[aria-label="연결 방식"]', "cloudflare");
  check("연결 방식을 바꿔도 선택한 OS 유지", await page.$eval(os, (el) => el.value === "ubuntu-desktop"));
  await page.keyboard.press("Escape");
  await page.waitForSelector("dialog[open]", { hidden: true });
  await page.click(".more-row button").catch(() => page.click(".more-row"));
  const start = '.dtable-body button[aria-label$=" 시작"]';
  await page.waitForSelector(start);
  const pressStart = () => page.$eval(start, (el) => el.click());
  await pressStart();
  const confirm = '.is-confirm[aria-label$="시작 확인"]';
  await page.waitForSelector(confirm);
  check("시작 확인 중에는 취소에 포커스, 요청 없음", await page.evaluate(() => document.activeElement.textContent === "취소" && !window.__actions?.length));
  await page.keyboard.press("Escape");
  check("확인을 취소하면 시작하지 않음", !(await page.$(confirm)) && await page.evaluate(() => !window.__actions?.length));
  await pressStart();
  await page.click(confirm + " .is-start");
  check("확정 후 선택한 컨테이너를 한 번만 시작", await waitFor(page, () => window.__actions?.length === 1 && window.__actions[0].startsWith("start ")));
  check("개요 및 Docker 화면 오류 없음", !page.__errors.length, page.__errors.join(" | "));
  await page.close();

  const settings = await openApp(browser, { query: "?window=settings&tab=servers", goDocker: false, mock: { label: "settings" } });
  const platform = '.settings-window select[aria-label="G10 OS 유형"]';
  await settings.waitForSelector(platform);
  check("기존 설정은 OS 미지정", await settings.$eval(platform, (el) => el.value === ""));
  await settings.select(platform, "proxmox");
  check("편집한 서버만 유형을 저장", await waitFor(settings, () =>
    window.__saved?.servers[0].platform === "proxmox" && !window.__saved.servers[1].platform));
  await settings.select(platform, "");
  check("미지정으로 되돌리면 기존 프로필 형태를 유지", await waitFor(settings, () => !("platform" in window.__saved.servers[0])));
  await settings.close();
} finally {
  await browser.close();
}
process.exit(summary("smoke-mac-features") ? 1 : 0);
