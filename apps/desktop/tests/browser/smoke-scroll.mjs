import { check, summary, launch, openApp, sleep, clickText, typeInto, waitFor } from "./lib.mjs";

const browser = await launch();
const sampleScroll = (page, ms) => page.evaluate((limit) => new Promise((resolve) => { const el = document.querySelector(".main-scroll"); const out = []; const t0 = performance.now(); const id = setInterval(() => { out.push(Math.round(el.scrollTop)); if (performance.now() - t0 > limit) { clearInterval(id); resolve(out); } }, 80); }), ms);
try {
  // ── 컨테이너가 많은 서버: 갱신 · 출력 패널이 보던 위치를 건드리지 않음 ──
  let page = await openApp(browser, { width: 1260, height: 820, mock: { manyContainers: 30, fuzz: 1, consoleOn: true, control: true } });
  await page.evaluate(() => { document.querySelector(".main-scroll").scrollTop = 400; });
  await sleep(300);
  const top = () => page.evaluate(() => Math.round(document.querySelector(".main-scroll").scrollTop));
  check("스크롤을 400px로 내림", Math.abs((await top()) - 400) <= 2, String(await top()));
  const a = await sampleScroll(page, 12000);
  const maxStep = Math.max(...a.slice(1).map((v, i) => Math.abs(v - a[i])));
  check("실시간 갱신(흔들리는 데이터) 12초 동안 맨 위로 튀지 않고 한 번에 큰 폭(>120px)으로 움직이지 않음", Math.min(...a) > 100 && maxStep <= 120, `범위 ${Math.min(...a)}–${Math.max(...a)} · 최대 한 번 이동 ${maxStep}px`);
  // 데이터를 멈춘 상태에서 입력줄 출력 패널이 열리고 흘러도 보던 줄이 그대로(출력 패널은 스크롤 영역 밖이라 아래쪽만 줄어듭니다)
  await page.click('button[aria-label="실시간 갱신 일시정지"]');
  await sleep(400);
  const pick = await page.evaluate(() => { const rows = [...document.querySelectorAll(".dtable-body")]; return rows.find((r) => r.getBoundingClientRect().top > 300).querySelector(".cell-title").textContent; });
  const posOf = (name) => page.evaluate((n) => { const el = [...document.querySelectorAll(".dtable-body")].find((r) => r.querySelector(".cell-title").textContent === n); return Math.round(el.getBoundingClientRect().top); }, pick);
  const p0 = await posOf(pick); const s0 = await top();
  await typeInto(page, ".console-input", "logs -f nginx");
  await sleep(250);
  await page.keyboard.press("Enter");
  await waitFor(page, () => document.querySelectorAll(".console-line").length >= 3, null, 4000);
  await sleep(600);
  const p1 = await posOf(pick); const s1 = await top();
  check("출력 패널이 열리고 로그가 흘러도 보던 줄 위치 · 스크롤 위치가 그대로", Math.abs(p0 - p1) <= 1 && Math.abs(s0 - s1) <= 1, JSON.stringify({ pick, p0, p1, s0, s1 }));
  await clickText(page, ".console-run.is-stop", "중지");
  await sleep(500);
  const p2 = await posOf(pick);
  check("출력 패널이 닫혀도(지우기) 보던 줄 위치가 그대로", await (async () => { await page.click('button[aria-label="출력 닫기"]'); await sleep(300); return Math.abs((await posOf(pick)) - p0) <= 1 && Math.abs(p2 - p0) <= 1; })());
  await page.click('button[aria-label="실시간 갱신 재개"]');
  await sleep(300);
  await page.evaluate(() => { document.querySelector(".main-scroll").scrollTop = 0; });
  const d = await sampleScroll(page, 4000);
  check("맨 위에서는 맨 위에 머무름", Math.max(...d) <= 1, `${Math.min(...d)}–${Math.max(...d)}`);
  check("페이지 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();

  // ── 사용량 상위를 펼친 채 갱신: 순위 줄 수(‘기타’ 줄)가 바뀌어 위쪽 높이가 달라져도 보던 표가 움직이지 않음 ──
  page = await openApp(browser, { width: 1260, height: 560, mock: { fuzz: 1, consoleOn: true, control: true } });
  const toggleTop = () => page.evaluate(() => Math.round(document.querySelector(".dsum-toggle").getBoundingClientRect().top));
  const t0 = await toggleTop();
  await clickText(page, ".dsum-toggle", "Docker CPU");
  await sleep(400);
  check("맨 위에서 ‘Docker CPU’를 눌러 사용량 상위를 펼치면 단추는 그대로, 내용은 아래로 밀림", Math.abs((await toggleTop()) - t0) <= 1 && (await page.evaluate(() => document.querySelector(".ranking").getBoundingClientRect().height)) > 150);
  // 순위 영역이 화면 위쪽으로 완전히 벗어나도록(보던 곳은 표) 내립니다: 이때 순위 줄 수가 바뀌면 보던 내용이 통째로 밀리기 쉽습니다.
  await page.evaluate(() => { const el = document.querySelector(".main-scroll"); const rank = document.querySelector(".ranking").getBoundingClientRect(); el.scrollTop = el.scrollTop + (rank.bottom - el.getBoundingClientRect().top) + 40; });
  await sleep(400);
  check("순위 영역이 화면 위쪽으로 벗어남(보는 곳은 표)", await page.evaluate(() => document.querySelector(".ranking").getBoundingClientRect().bottom < document.querySelector(".main-scroll").getBoundingClientRect().top));
  const tracked = await page.evaluate(() => new Promise((resolve) => {
    const el = document.querySelector(".main-scroll");
    const tableTop = () => Math.round(document.querySelector(".table-wrap").getBoundingClientRect().top - el.getBoundingClientRect().top);
    const rankHeight = () => Math.round(document.querySelector(".ranking").getBoundingClientRect().height);
    const tops = []; const heights = new Set(); const start = performance.now();
    const id = setInterval(() => { tops.push(tableTop()); heights.add(rankHeight()); if (performance.now() - start > 16000) { clearInterval(id); resolve({ tops, heights: [...heights] }); } }, 80);
  }));
  const spread = Math.max(...tracked.tops) - Math.min(...tracked.tops);
  console.log(`  (갱신 중 순위 영역 높이가 가진 값: ${tracked.heights.join(", ")}px · 표 위치 범위 ${Math.min(...tracked.tops)}–${Math.max(...tracked.tops)})`);
  check("순위 영역의 높이가 갱신 중 실제로 바뀜(시험이 의미 있음)", tracked.heights.length >= 2, JSON.stringify(tracked.heights));
  check("위쪽 높이가 바뀌어도 보던 표 위치가 그대로(스크롤 보정)", spread <= 3, `spread=${spread}`);
  check("페이지 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();
} finally { await browser.close(); }
process.exit(summary("smoke-scroll") ? 1 : 0);
