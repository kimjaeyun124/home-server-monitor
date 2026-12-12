import { check, summary, launch, openApp, sleep, text, count, exists, clickText } from "./lib.mjs";

/** "더 깔끔하게 · 더 단순하게" 정리를 지키는 점검: 개요 · 컨테이너 상세 · 설정(서버) */
const browser = await launch();
try {
  console.log("개요");
  let page = await openApp(browser, { mock: { consoleOn: true, control: true }, goDocker: false });
  check("차트 머리글에 평균 · 최대 · 캐시 같은 보조 수치가 없음", !/평균|최대|캐시|스왑|경고 \d+°/.test(await page.evaluate(() => document.querySelector(".metric-grid").textContent)));
  check("차트 네 개(CPU · CPU 온도 · 메모리 · 네트워크)", (await count(page, ".metric")) === 4);
  check("Docker 표는 최대 5줄(문제 있는 것부터)", (await count(page, ".ctable-row:not(.ctable-head)")) === 5 && /재시작 중/.test(await text(page, ".ctable-row:not(.ctable-head)") ?? ""));
  check("‘외 3개 · 모두 보기 ›’", /외 3개 · 모두 보기/.test(await text(page, ".more-row") ?? ""));
  check("표 머리글은 이름 · 상태 · CPU · 메모리(가동 시간 칸 없음)", (await page.$$eval(".ctable-head [role=columnheader]", (els) => els.map((el) => el.textContent.trim()).join())) === "이름,상태,CPU,메모리");
  check("머리글 설명이 짧음(‘8개 중 6개 실행 중’)", (await text(page, ".block-note:last-of-type")) !== null && /8개 중 6개 실행 중$/.test((await page.$$eval(".block-note", (els) => els.map((el) => el.textContent.trim()))).find((t) => /실행 중/.test(t)) ?? ""));
  const closeListeners = () => page.evaluate(() =>
    window.__calls.filter(c => c.cmd === "plugin:event|listen" && c.args.event === "close-request").length);
  const registered = await closeListeners();
  await page.click(".add-server");
  await page.waitForSelector('dialog[open] #f-host');
  const inDialog = async () => page.evaluate(() => !!document.activeElement.closest("dialog[open] form.sheet"));
  let trapped = await inDialog();
  for (const reverse of [false, true]) {
    if (reverse) await page.keyboard.down("Shift");
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press("Tab");
      trapped = trapped && await inDialog();
    }
    if (reverse) await page.keyboard.up("Shift");
  }
  check("서버 추가 창의 양방향 포커스 순환", trapped);
  await page.keyboard.press("Escape");
  await page.waitForSelector("dialog[open]", { hidden: true });
  check("Esc로 닫으면 서버 추가 단추로 복귀", await page.evaluate(() => document.activeElement.matches(".add-server")));
  await clickText(page, ".more-row", "외 3개", { exact: false });
  await sleep(500);
  check("‘모두 보기’는 Docker 화면으로", (await count(page, ".dtable-body")) === 8);
  check("화면 전환 후에도 닫기 이벤트 재등록 없음", registered > 0 && await closeListeners() === registered);
  await page.close();
  page = await openApp(browser, { mock: { consoleOn: true, control: true, manyContainers: 30 }, goDocker: false });
  check("컨테이너가 많아도 개요의 Docker 표는 5줄 + ‘외 N개’", (await count(page, ".ctable-row:not(.ctable-head)")) === 5 && /외 33개/.test(await text(page, ".more-row") ?? ""), await text(page, ".more-row"));
  await page.close();

  console.log("컨테이너 상세");
  page = await openApp(browser, { mock: { consoleOn: true, control: true } });
  await page.evaluate(() => document.querySelector(".dtable-body:nth-of-type(4)").click());
  await sleep(800);
  check("정보는 처음에 네 가지(상태 · 가동 시간 · 재시작 횟수 · 이미지)", (await page.$$eval(".info-cell .info-key", (els) => els.map((el) => el.textContent).join())) === "상태,가동 시간,재시작 횟수,이미지");
  check("‘자세히’가 접혀 있음", (await page.$eval(".info-more", (el) => el.getAttribute("aria-expanded"))) === "false");
  await page.click(".info-more");
  await sleep(200);
  check("‘자세히’를 누르면 여덟 가지(ID · 생성 · 시작 · 메모리 제한 추가)", (await page.$$eval(".info-cell .info-key", (els) => els.map((el) => el.textContent).join())) === "상태,가동 시간,재시작 횟수,이미지,컨테이너 ID,생성,시작,메모리 제한" && /간단히/.test(await text(page, ".info-more") ?? ""));
  check("펼침 상태를 기억", (await page.evaluate(() => localStorage.getItem("hsm.detailMore"))) === "1");
  await page.click(".info-more");
  await sleep(150);
  check("‘간단히’로 다시 접힘 · 기억", (await count(page, ".info-cell")) === 4 && (await page.evaluate(() => localStorage.getItem("hsm.detailMore"))) === "0");
  check("차트 머리글 보조 수치 없음(평균 · 최대 · 제한 대비)", !/평균|최대|제한 대비/.test(await page.evaluate(() => document.querySelector(".metric-grid").textContent)));
  check("차트 네 개 · 작업 단추 다섯(로그 · 터미널 · 재시작 · 종료 · 삭제)", (await count(page, ".metric")) === 4 && (await count(page, ".detail-actions button")) === 5);
  check("페이지 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();

  console.log("설정 · 서버");
  page = await openApp(browser, { mock: { consoleOn: true, servers: 1 }, query: "?window=settings", goDocker: false });
  await page.evaluate(() => [...document.querySelectorAll("button, [role=tab]")].find((n) => n.textContent.trim() === "서버")?.click());
  await sleep(500);
  check("서버가 한 대면 선택 막대 없음", !(await exists(page, '.segmented[aria-label="서버 선택"]')));
  check("안내문이 짧음(각 묶음의 안내 250자 이하, 전체 600자 이하)", await page.$$eval(".form-note", (els) => els.length === 3 && els.every((el) => el.textContent.length <= 250) && els.reduce((sum, el) => sum + el.textContent.length, 0) <= 600));
  await page.close();
  page = await openApp(browser, { mock: { consoleOn: true }, query: "?window=settings", goDocker: false });
  await page.evaluate(() => [...document.querySelectorAll("button, [role=tab]")].find((n) => n.textContent.trim() === "서버")?.click());
  await sleep(500);
  await clickText(page, '.segmented[aria-label="서버 선택"] button', "NAS");
  await sleep(300);
  check("NAS를 고르면 NAS 설정만 보임", (await count(page, 'button[role="switch"][aria-label^="NAS "]')) >= 3 && (await count(page, 'button[role="switch"][aria-label^="G10 "]')) === 0 && /NAS/.test(await text(page, ".form-title") ?? ""));
  await page.close();
} finally { await browser.close(); }
process.exit(summary("smoke-simple") ? 1 : 0);
