import { check, summary, launch, openApp, sleep, text, count, exists, calls, clickText, typeInto, shot } from "./lib.mjs";

const browser = await launch();
const heights = {};
try {
  // ── 넓은 창: 표 ───────────────────────────────────────────────
  console.log("넓은 창 (1260×820) · 표");
  let page = await openApp(browser, { width: 1260, height: 820, mock: { control: true } });
  check("Docker 화면이 열림", await exists(page, ".dsum") && await exists(page, ".dtable"));
  const headers = await page.$$eval(".dtable-head [role=columnheader]", (els) => els.map((el) => el.textContent.replace(/[↑↓]/g, "").trim()));
  check("표 머리글: 이름·상태·포트·CPU·메모리(+숨은 작업 칸)", JSON.stringify(headers.filter(Boolean)) === JSON.stringify(["이름", "상태", "포트", "CPU", "메모리", "작업"]), JSON.stringify(headers));
  check("네트워크 · 디스크 I/O · 가동 시간 칸이 표에서 빠짐", !headers.some((h) => /네트워크|디스크|가동/.test(h)));
  check("행이 8개", (await count(page, ".dtable-body")) === 8);
  check("요약 줄 왼쪽이 상태 필터(개수 포함): 전체 8 · 실행 중 6 · 중지 1 · 문제 1", (await text(page, ".dsum-filter")).replace(/\s/g, "") === "컨테이너전체8실행중6중지1문제1", await text(page, ".dsum-filter"));
  check("필터 줄이 따로 없음(요약 줄 하나로 합침)", !(await exists(page, ".list-head")) && (await count(page, ".segmented")) === 1);
  check("요약 줄이 세 칸(수 · CPU · 메모리)", (await count(page, ".dsum > *")) === 3);
  check("요약의 CPU · 메모리 값", /18\.6/.test(await text(page, ".dsum-metric:nth-of-type(2)")) && /5\.1/.test(await text(page, ".dsum-metric:nth-of-type(3)")), `${await text(page, ".dsum-metric:nth-of-type(2)")} | ${await text(page, ".dsum-metric:nth-of-type(3)")}`);
  check("사용량 상위는 기본으로 접혀 있음(CPU · 메모리 이름이 단추)", !(await exists(page, ".ranking")) && (await page.$$eval(".dsum-toggle", (els) => els.map((el) => el.getAttribute("aria-expanded")).join())) === "false,false");
  heights.wide = await page.$eval(".main-scroll", (el) => ({ scroll: el.scrollHeight, client: el.clientHeight }));
  check("컨테이너 8개가 스크롤 없이 한 화면에 들어옴", heights.wide.scroll <= heights.wide.client, JSON.stringify(heights.wide));
  const rowHeight = await page.$eval(".dtable-body", (el) => el.getBoundingClientRect().height);
  check("행 높이 56px(전 46px) — 여유 있는 간격", Math.abs(rowHeight - 56) < 1, String(rowHeight));

  // 상태 칸
  const statusCells = await page.$$eval(".dtable-body", (rows) => rows.map((row) => ({ name: row.querySelector(".cell-title").textContent, state: row.querySelector(".cell-state").textContent.replace(/\s+/g, " ").trim(), up: row.querySelector(".cell-uptime")?.textContent ?? null })));
  const byName = Object.fromEntries(statusCells.map((c) => [c.name, c]));
  check("재시작 중: ‘재시작 중 3회’, 가동 시간 줄 없음", /재시작 중\s*3회/.test(byName.vaultwarden.state) && byName.vaultwarden.up === null, JSON.stringify(byName.vaultwarden));
  check("중지됨: ‘중지됨 코드 0’ + ‘40분 전 종료’", /중지됨\s*코드 0/.test(byName["backup-cron"].state) && /40분 전 종료/.test(byName["backup-cron"].up ?? ""), JSON.stringify(byName["backup-cron"]));
  check("실행 중: 둘째 줄에 가동 시간", /2일 14시간/.test(byName["screenbridge-api"].up ?? "") && /12일/.test(byName.postgres.up ?? ""), JSON.stringify(byName.postgres));
  const statusLeft = await page.$$eval(".dtable-body .cell-state", (els) => els.map((el) => Math.round(el.getBoundingClientRect().left)));
  check("상태 칸의 첫 줄이 모두 같은 왼쪽 위치(가운데 정렬 아님)", new Set(statusLeft).size === 1, JSON.stringify(statusLeft));

  // 작업 단추: 호버 · 포커스 때만 보임
  const opacity = (sel) => page.$eval(sel, (el) => getComputedStyle(el).opacity);
  const firstRunning = ".dtable-body:nth-of-type(4)"; // 머리글이 1번째
  check("작업 단추는 평소에 숨김(opacity 0)", (await opacity(`${firstRunning} .cell-actions`)) === "0");
  await page.hover(firstRunning);
  await sleep(250);
  check("줄에 마우스를 올리면 작업 단추가 보임", (await opacity(`${firstRunning} .cell-actions`)) === "1");
  const runningButtons = await page.$$eval(`${firstRunning} .cell-actions button`, (els) => els.map((el) => el.getAttribute("aria-label")));
  check("실행 중 컨테이너: 로그 · 터미널 · 재시작 · 종료", runningButtons.length === 4 && /로그/.test(runningButtons[0]) && /터미널/.test(runningButtons[1]) && /재시작/.test(runningButtons[2]) && /종료/.test(runningButtons[3]), JSON.stringify(runningButtons));
  const stoppedButtons = await page.$$eval(".dtable-body:nth-of-type(3) .cell-actions button", (els) => els.map((el) => el.getAttribute("aria-label")));
  check("중지된 컨테이너: 로그 · 시작", stoppedButtons.length === 2 && /로그/.test(stoppedButtons[0]) && /시작/.test(stoppedButtons[1]), JSON.stringify(stoppedButtons));
  await page.mouse.move(5, 5);
  await sleep(250);
  check("마우스가 벗어나면 다시 숨김", (await opacity(`${firstRunning} .cell-actions`)) === "0");
  await page.focus(`${firstRunning}`);
  await sleep(250);
  check("키보드로 줄에 들어가도 작업 단추가 보임", (await opacity(`${firstRunning} .cell-actions`)) === "1");
  await page.$eval("body", (b) => b.focus());
  // 종료 확인이 열리면 마우스가 없어도 계속 보임
  await page.hover(firstRunning);
  await page.evaluate((sel) => document.querySelector(`${sel} .cell-actions button[aria-label$="종료"]`).click(), firstRunning);
  await sleep(150);
  await page.mouse.move(5, 5);
  await sleep(250);
  check("종료 확인 중에는 마우스가 벗어나도 보임", (await opacity(`${firstRunning} .cell-actions`)) === "1");
  await page.keyboard.press("Escape");

  // 정렬 · 필터 · 검색
  await clickText(page, ".sort-btn", "CPU");
  await sleep(200);
  const cpuOrder = await page.$$eval(".dtable-body .cell-title", (els) => els.map((el) => el.textContent));
  check("CPU 머리글을 누르면 CPU 높은 순", cpuOrder[0] === "screenbridge-api" && cpuOrder[1] === "postgres", JSON.stringify(cpuOrder.slice(0, 3)));
  check("정렬 중인 머리글에 aria-sort", (await page.$eval(".dtable-head [aria-sort=descending]", (el) => el.textContent.includes("CPU"))));
  await clickText(page, ".segmented button", "문제 1", { exact: false });
  await sleep(200);
  check("‘문제’ 필터: vaultwarden 한 줄", (await count(page, ".dtable-body")) === 1 && (await text(page, ".dtable-body .cell-title")) === "vaultwarden");
  await clickText(page, ".segmented button", "전체 8", { exact: false });
  await typeInto(page, ".search-field input", "nginx");
  await sleep(250);
  check("검색: nginx 한 줄", (await count(page, ".dtable-body")) === 1);
  await typeInto(page, ".search-field input", "zzzz");
  await sleep(250);
  check("검색 결과 없음 안내 + 필터 지우기", /조건과 일치하는 컨테이너가 없습니다/.test(await text(page, ".no-results") ?? ""));
  await clickText(page, ".no-results .link", "필터 지우기");
  await sleep(250);
  check("필터 지우기 후 8줄", (await count(page, ".dtable-body")) === 8);

  // 사용량 상위 접고 펴기 · 기억
  await clickText(page, ".dsum-toggle", "Docker CPU");
  await sleep(200);
  check("‘Docker CPU’를 누르면 사용량 상위가 펼쳐짐(CPU · 메모리 두 열, 두 단추 모두 펼침 상태)", (await count(page, ".ranking .ranking-col")) === 2 && (await page.$$eval(".dsum-toggle", (els) => els.map((el) => el.getAttribute("aria-expanded")).join())) === "true,true");
  const rankRows = await count(page, ".ranking-row");
  check("순위 줄(CPU 6 + 메모리 6, ‘기타’ 포함)", rankRows === 12, String(rankRows));
  check("펼침 상태를 기억(localStorage)", (await page.evaluate(() => localStorage.getItem("hsm.dockerRanking"))) === "1");
  heights.wideRank = await page.$eval(".main-scroll", (el) => el.scrollHeight);
  await page.screenshot({ path: shot("docker-wide-ranking.png") });
  await page.reload({ waitUntil: "networkidle0" });
  await sleep(1500);
  await page.evaluate(() => [...document.querySelectorAll(".nav-item")].find((n) => n.textContent.includes("Docker")).click());
  await sleep(600);
  check("다시 열어도 펼쳐져 있음", await exists(page, ".ranking"));
  await clickText(page, ".dsum-toggle", "Docker 메모리");
  await sleep(150);
  check("‘Docker 메모리’를 눌러도 접힘 · 기억", !(await exists(page, ".ranking")) && (await page.evaluate(() => localStorage.getItem("hsm.dockerRanking"))) === "0");
  check("웹 포트 링크 안내 줄은 없음(칩의 말풍선에 있음)", !(await exists(page, ".link-note")) && /열기/.test(await page.$eval(".port-chip.is-link", (el) => el.title)));
  check("페이지 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();

  // ── 중간 폭: 카드 ─────────────────────────────────────────────
  console.log("중간 폭 (1000×760) · 카드");
  page = await openApp(browser, { width: 1000, height: 760, mock: { control: true } });
  check("표 대신 카드 목록", !(await exists(page, ".table-wrap")) && (await page.$eval(".stack", (el) => el.offsetParent !== null)));
  check("카드 8개", (await count(page, ".stack-row")) === 8);
  check("카드에서 네트워크 · 디스크 줄(stack-line3)이 없음", !(await exists(page, ".stack-line3")));
  const cardTop = await page.$$eval(".stack-top .stack-status", (els) => els.map((el) => el.textContent.trim()));
  check("카드 상단에 상태와 가동 시간", cardTop.some((t) => /실행 중 · 2일 14시간/.test(t)) && cardTop.some((t) => /중지됨 코드 0 · 40분 전 종료/.test(t)) && cardTop.some((t) => /재시작 중 3회/.test(t)), JSON.stringify(cardTop));
  heights.mid = await page.$eval(".main-scroll", (el) => el.scrollHeight);
  check("카드의 작업 단추는 항상 보임(호버 없음)", (await page.$eval(".stack-row .act-group", (el) => getComputedStyle(el.parentElement).opacity)) === "1");
  const overflowMid = await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth && document.querySelector(".main-scroll").scrollWidth <= document.querySelector(".main-scroll").clientWidth);
  check("가로 넘침 없음", overflowMid);
  check("요약이 두 줄(수 / CPU · 메모리)로 접힘", await page.$eval(".dsum", (el) => getComputedStyle(el).gridTemplateColumns.split(" ").length === 2));
  check("페이지 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();

  // ── 좁은 창 ───────────────────────────────────────────────────
  console.log("좁은 창 (560×760)");
  page = await openApp(browser, { width: 560, height: 760, mock: { control: true } });
  check("카드 8개 · 가로 넘침 없음", (await count(page, ".stack-row")) === 8 && await page.evaluate(() => document.querySelector(".main-scroll").scrollWidth <= document.querySelector(".main-scroll").clientWidth));
  check("페이지 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.screenshot({ path: shot("docker-560.png") });
  await page.close();

  // ── 상태별 화면 ───────────────────────────────────────────────
  console.log("상태별 화면");
  page = await openApp(browser, { width: 1260, height: 820, mock: { dockerScenario: "unreachable" } });
  check("Docker 연결 불가: 요약 · 표 없이 안내만", !(await exists(page, ".dsum")) && !(await exists(page, ".dtable")) && /연결할 수 없음/.test(await text(page, ".state-title") ?? ""));
  check("명령 입력줄은 꺼진 한 줄로 보임", await exists(page, ".console.is-off"));
  await page.close();
  page = await openApp(browser, { width: 1260, height: 820, mock: { dockerScenario: "empty-ok" } });
  check("컨테이너 없음: 안내만", !(await exists(page, ".dtable")) && /컨테이너 없음/.test(await text(page, ".state-title") ?? ""));
  await page.close();
  page = await openApp(browser, { width: 1260, height: 820, mock: { manyContainers: 30, manyStopped: 10 } });
  check("컨테이너 48개: 표가 그려지고 스크롤됨", (await count(page, ".dtable-body")) === 48 && await page.$eval(".main-scroll", (el) => el.scrollHeight > el.clientHeight));
  heights.many = await page.$eval(".main-scroll", (el) => el.scrollHeight);
  await page.close();

  // ── 어두운 모드 ───────────────────────────────────────────────
  console.log("어두운 모드");
  page = await openApp(browser, { width: 1260, height: 820, scheme: "dark", mock: { control: true, consoleOn: true } });
  await page.hover(".dtable-body:nth-of-type(4)");
  await sleep(250);
  await page.screenshot({ path: shot("docker-wide-dark.png") });
  check("어두운 모드에서도 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();

  page = await openApp(browser, { mock: { manyContainers: 292, noLive: true, control: true } });
  const visible = await count(page, ".dtable-body");
  check("300개 중 화면 근처의 행만 만들고 표에는 머리글을 포함한 전체 행 수 표시",
    visible > 0 && visible <= 60 && await exists(page, '.dtable[aria-rowcount="301"]'));
  check("각 행의 데이터와 작업에 셀 역할 지정", await page.$$eval(".dtable-body", rows =>
    rows.every(row => row.querySelectorAll('[role="cell"]').length === document.querySelectorAll('[role="columnheader"]').length)));
  await page.$eval(".main-scroll", el => { el.scrollTop = el.scrollHeight; });
  const last = '.dtable-body[aria-rowindex="301"]';
  await page.waitForSelector(last, { visible: true });
  check("끝까지 내려도 전체 행을 동시에 만들지 않음", await count(page, ".dtable-body") <= 60);
  await page.focus(last);
  await page.keyboard.press("Enter");
  await page.waitForSelector(".info-more");
  await page.click('[aria-label="Docker 목록으로 돌아가기"]');
  await page.waitForSelector(last, { visible: true });
  check("상세에서 돌아오면 마지막 행의 위치 유지", await page.$eval(".main-scroll", el => el.scrollHeight - el.scrollTop - el.clientHeight < 2));
  await typeInto(page, ".search-field input", "vaultwarden");
  check("화면 밖 컨테이너도 검색 가능", (await count(page, ".dtable-body")) === 1 && (await text(page, ".cell-title")) === "vaultwarden");
  check("긴 목록에서 페이지 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();

  console.log(`\n화면 높이(scrollHeight): 넓은 창 ${heights.wide.scroll}px(전: 약 924px), 순위 펼침 ${heights.wideRank}px, 중간 폭 카드 ${heights.mid}px(전: 약 1902px), 48개 ${heights.many}px`);
} finally {
  await browser.close();
}
process.exit(summary("smoke-redesign") ? 1 : 0);
