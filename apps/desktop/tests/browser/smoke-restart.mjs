import { check, summary, launch, openApp, sleep, text, count, exists, clickText, waitFor, shot } from "./lib.mjs";

/** 서버를 재시동하는 동안 · 앱을 켰는데 서버에 못 닿을 때에도 Docker 목록이 비지 않고 마지막으로 본 목록을 보여 주는지 */
const browser = await launch();
const SEED = (ageMs) => `localStorage.setItem("hsm.lastDocker.g10", JSON.stringify({ snapshot: window.__mock.snapshot(Date.now()), at: Date.now() - ${ageMs} }));`;
const rows = (page) => count(page, ".dtable-body");
const banner = (page) => text(page, ".content-banner");
const opacity = (page) => page.$eval(".content-body", (el) => el.style.opacity);
const sidebar = (page) => text(page, ".nav-item.is-selected");
const subtitle = (page) => text(page, ".toolbar-sub");
const mock = { consoleOn: true, control: true, slow: 0 };

try {
  console.log("S1 · 서버가 내려감(재시동 중, 에이전트도 안 보임)");
  let page = await openApp(browser, { mock });
  check("처음엔 정상: 8줄 · 안내 없음", (await rows(page)) === 8 && (await banner(page)) === null && (await opacity(page)) === "1");
  check("정상일 때 마지막 목록이 이 Mac에 저장됨", await page.evaluate(() => { const v = JSON.parse(localStorage.getItem("hsm.lastDocker.g10") || "null"); return !!v && v.snapshot.docker.containers.length === 8 && typeof v.at === "number"; }));
  await page.evaluate(() => { window.__netDown = true; });
  await waitFor(page, () => /서버에 연결할 수 없습니다/.test(document.querySelector(".content-banner")?.textContent ?? ""), null, 20000);
  check("서버가 내려가면 마지막 목록은 그대로 흐리게(8줄 · 0.62)", (await rows(page)) === 8 && (await opacity(page)) === "0.62");
  check("‘서버에 연결할 수 없습니다 … 마지막으로 받은 데이터’ 안내", /마지막 수신/.test(await banner(page) ?? ""), await banner(page));
  await page.evaluate(() => { window.__netDown = false; });
  await clickText(page, ".content-banner .btn", "지금 재시도");
  await waitFor(page, () => !document.querySelector(".content-banner") && document.querySelector(".content-body")?.style.opacity === "1", null, 15000);
  check("서버가 돌아오면 안내가 사라지고 선명하게 돌아옴", (await banner(page)) === null && (await opacity(page)) === "1" && (await rows(page)) === 8);
  await page.close();

  console.log("S2 · 에이전트는 살아 있는데 Docker 엔진만 응답하지 않음(재시동 직후)");
  page = await openApp(browser, { mock });
  await page.evaluate(() => { window.__dockerMode = "unreachable"; });
  await sleep(2500);
  check("처음 몇 초는 그대로(일시적인 값 무시)", (await rows(page)) === 8 && (await banner(page)) === null);
  await waitFor(page, () => !!document.querySelector(".content-banner"), null, 12000);
  const b2 = await banner(page);
  check("‘Docker 엔진이 응답하지 않습니다’ 안내 + 마지막 목록 시각", /Docker 엔진이 응답하지 않습니다/.test(b2 ?? "") && /마지막으로 본 목록/.test(b2 ?? "") && /다시 시작되는 중일 수 있어요/.test(b2 ?? ""), b2);
  check("목록(8줄)이 사라지지 않고 흐리게 남음", (await rows(page)) === 8 && (await opacity(page)) === "0.62" && !(await exists(page, ".state-title")));
  check("엔진 응답이 없으면 시작 · 종료 · 재시작 단추는 없음(로그 · 터미널만)", await page.$$eval(".dtable-body:nth-of-type(4) .cell-actions button", (els) => els.map((el) => el.getAttribute("aria-label")).every((label) => /로그|터미널/.test(label))));
  check("사이드바는 사실대로 ‘연결 안 됨’", /연결 안 됨/.test(await sidebar(page) ?? ""), await sidebar(page));
  check("제목 줄에 ‘Docker 엔진 응답 없음 · 마지막 목록’", /Docker 엔진 응답 없음 · 마지막 목록/.test(await subtitle(page) ?? ""), await subtitle(page));
  await page.screenshot({ path: shot("restart-engine-down.png") });
  // 컨테이너 상세도 같은 값으로 보임
  await page.evaluate(() => document.querySelector(".dtable-body:nth-of-type(4)").click());
  await sleep(700);
  check("상세 화면에서도 같은 안내 + 컨테이너 정보가 보임", /Docker 엔진이 응답하지 않습니다/.test(await banner(page) ?? "") && (await exists(page, ".info-grid")), await banner(page));
  await page.click('button[aria-label="Docker 목록으로 돌아가기"]');
  await sleep(500);
  await page.evaluate(() => { window.__dockerMode = "live"; });
  await waitFor(page, () => !document.querySelector(".content-banner"), null, 10000);
  check("엔진이 돌아오면 자동으로 선명하게 갱신", (await banner(page)) === null && (await opacity(page)) === "1" && (await rows(page)) === 8);
  check("페이지 오류 없음", page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();

  console.log("S3 · 앱을 켰는데 서버에 못 닿음(Mac을 막 재시작한 경우 등)");
  page = await openApp(browser, { mock, init: `${SEED(2 * 3600 * 1000)} window.__netDown = true;` });
  check("저장해 둔 마지막 목록(8줄)이 바로 보임", (await rows(page)) === 8);
  const b3 = await banner(page);
  check("‘서버에 연결하는 중입니다’ + 몇 시에 본 목록인지", /서버에 연결하는 중입니다|서버에 연결할 수 없습니다/.test(b3 ?? "") && /마지막으로 본 목록/.test(b3 ?? ""), b3);
  check("흐리게(0.62) 표시", (await opacity(page)) === "0.62");
  check("0개로 보이지 않음(요약에 0이 없음)", !/^0컨테이너/.test((await text(page, ".dsum")) ?? ""), await text(page, ".dsum"));
  await waitFor(page, () => /서버에 연결할 수 없습니다/.test(document.querySelector(".content-banner")?.textContent ?? ""), null, 25000);
  check("계속 안 닿으면 ‘서버에 연결할 수 없습니다 · n초 후 다시 시도’", /서버에 연결할 수 없습니다/.test(await banner(page) ?? "") && /초 후 다시 시도/.test(await banner(page) ?? ""), await banner(page));
  await page.screenshot({ path: shot("restart-launch-offline-cached.png") });
  await page.evaluate(() => { window.__netDown = false; });
  await clickText(page, ".content-banner .btn", "지금 재시도");
  await waitFor(page, () => !document.querySelector(".content-banner") && document.querySelector(".content-body")?.style.opacity === "1", null, 15000);
  check("연결되면 실제 값으로 바뀜(안내 없음 · 선명)", (await banner(page)) === null && (await opacity(page)) === "1" && (await rows(page)) === 8);
  check("방금 받은 목록이 저장소에 다시 저장됨", await page.evaluate(() => Date.now() - JSON.parse(localStorage.getItem("hsm.lastDocker.g10")).at < 120000));
  await page.close();

  console.log("S3b · 처음부터 연결이 안 되고 저장해 둔 목록도 없음");
  page = await openApp(browser, { mock, init: "window.__netDown = true;" });
  await waitFor(page, () => !!document.querySelector(".state-title"), null, 25000);
  check("0개 표시 대신 ‘서버에 연결할 수 없음’ 안내 + 재시도", /서버에 연결할 수 없음/.test(await text(page, ".state-title") ?? "") && (await exists(page, ".state-actions .btn")) && !(await exists(page, ".dsum")), await text(page, ".state-title"));
  check("안내가 무엇을 확인할지 알려 줌", /서버가 켜져 있는지/.test(await text(page, ".state-body") ?? ""));
  await page.screenshot({ path: shot("restart-launch-offline-empty.png") });
  await page.evaluate(() => { window.__netDown = false; });
  await clickText(page, ".state-actions .btn", "지금 재시도");
  await waitFor(page, () => document.querySelectorAll(".dtable-body").length === 8, null, 15000);
  check("연결되면 목록이 나타남", (await rows(page)) === 8 && !(await exists(page, ".state-title")));
  await page.close();

  console.log("그 밖의 경우");
  page = await openApp(browser, { mock: { ...mock, dockerScenario: "empty-ok" }, init: SEED(3600 * 1000) });
  check("컨테이너가 정말 0개이면 오래된 목록 대신 ‘컨테이너 없음’", /컨테이너 없음/.test(await text(page, ".state-title") ?? "") && (await banner(page)) === null && (await rows(page)) === 0);
  await page.close();
  page = await openApp(browser, { mock, init: `${SEED(3600 * 1000)} localStorage.setItem("hsm.lastDocker.removed-server", JSON.stringify({ snapshot: window.__mock.snapshot(Date.now()), at: Date.now() }));` });
  check("설정에 없는 서버의 저장 기록은 정리됨", await page.evaluate(() => localStorage.getItem("hsm.lastDocker.removed-server") === null && localStorage.getItem("hsm.lastDocker.g10") !== null));
  await page.close();
  page = await openApp(browser, { mock, init: `localStorage.setItem("hsm.lastDocker.g10", "{not json"); window.__netDown = true;` });
  await waitFor(page, () => !!document.querySelector(".state-title"), null, 25000);
  check("저장된 기록이 깨져 있어도 오류 없이 ‘서버에 연결할 수 없음’ 안내", /서버에 연결할 수 없음/.test(await text(page, ".state-title") ?? "") && page.__errors.length === 0, page.__errors.join(" | "));
  await page.close();
  page = await openApp(browser, { mock, init: `${SEED(40 * 24 * 3600 * 1000)} window.__netDown = true;` });
  await waitFor(page, () => !!document.querySelector(".state-title"), null, 25000);
  check("30일이 지난 기록은 쓰지 않음", /서버에 연결할 수 없음/.test(await text(page, ".state-title") ?? "") && (await rows(page)) === 0);
  await page.close();
} finally {
  await browser.close();
}
process.exit(summary("smoke-restart") ? 1 : 0);
