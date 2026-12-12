import { check, clickText, launch, openApp, summary } from "./lib.mjs";

// 취소된 요청도 응답을 돌려주어, 이미 도착한 응답과 서버 전환이 겹치는 경우까지 재현합니다.
function trackConnections() {
  window.sockets = [];
  window.WebSocket = class extends window.WebSocket {
    constructor(...args) {
      super(...args);
      // 개발 서버의 자동 새로고침 소켓은 에이전트 연결 수에서 제외합니다.
      if (new URL(args[0]).pathname === "/api/v1/stream") window.sockets.push(this);
    }
  };
  const fetchMock = window.fetch;
  window.fetch = async (url, options) => {
    const response = await fetchMock(url, options);
    if (window.blockPath && new URL(url).pathname.endsWith(window.blockPath)) {
      await new Promise(resolve => {
        window.held = { signal: options.signal, release: resolve };
      });
    }
    return response;
  };
}

const browser = await launch();
try {
  const page = await openApp(browser, { goDocker: false, init: `(${trackConnections})();` });
  const select = name => clickText(page, ".server-row", name, { exact: false });
  const active = () => page.evaluate(() => window.sockets.filter(socket => socket.readyState < 2).length);
  check("첫 서버 연결 1개", await active() === 1);

  for (const path of ["/history", "/auth/ws-ticket"]) {
    await select("NAS");
    await page.waitForFunction(() => window.sockets.at(-1).readyState === 3);
    await page.evaluate(path => { window.blockPath = path; }, path);
    await select("G10");
    await page.waitForFunction(() => !!window.held);
    await select("NAS");
    await page.waitForFunction(() => window.held.signal?.aborted, { timeout: 3000 });
    await page.evaluate(() => {
      window.blockPath = null;
      window.held.release();
      window.held = null;
    });
    await select("G10");
    await page.waitForFunction(() => window.sockets.at(-1).readyState === 1);
    check(`${path} 응답이 늦게 도착해도 현재 서버의 연결만 유지`, await active() === 1);
  }

  const count = await page.evaluate(() => {
    const socket = window.sockets.at(-1);
    socket.close();
    socket.onclose({});
    return window.sockets.length;
  });
  await page.waitForFunction(n => window.sockets.length > n && window.sockets.at(-1).readyState === 1, { timeout: 6000 }, count);
  check("현재 연결이 끊기면 재연결 1개", await active() === 1);
  check("페이지 오류 없음", !page.__errors.length, page.__errors.join(" | "));
} finally {
  await browser.close();
}
process.exitCode = summary("서버 전환과 재연결") ? 1 : 0;
