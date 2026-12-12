// check-cloud.sh에서 생성한 일회용 웹 빌드만 검사합니다.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const path = require('node:path');
const out = process.argv[2];
const url = 'http://127.0.0.1';
const dist = path.resolve('dist');
async function inspect(browser, width, height) {
  const page = await browser.newPage({ viewport: { width, height }, colorScheme: 'light', hasTouch: true });
  const errors = [];
  const label = (name) => page.getByLabel(name, { exact: true });
  const text = (name) => page.getByText(name, { exact: true });
  const save = (name) => page.screenshot({ path: out + '/' + width + '-' + name + '.png' });
  page.on('pageerror', (error) => errors.push(error.message));
  await page.route('**/*', (route) => {
    const u = new URL(route.request().url());
    const file = path.resolve(dist, u.pathname === '/' ? 'index.html' : '.' + decodeURIComponent(u.pathname));
    if (u.origin === url && file.startsWith(dist + path.sep) && !u.pathname.includes('/api/')) {
      if (u.pathname === '/favicon.ico') return route.fulfill({ status: 204 });
      return route.fulfill({ path: file });
    }
    errors.push('예기치 않은 외부 요청 또는 API 호출');
    return route.abort();
  });
  page.setDefaultTimeout(10000);
  try {
    await page.goto(url);
    await text('리소스 사용량').waitFor();
    await text('데모').waitFor();
    const nav = await page.getByRole('tablist').boundingBox();
    const chart = label('측정 시점 고정 또는 해제');
    await chart.locator('svg').waitFor();
    assert.ok(nav && (width < 720 ? nav.y > height * 0.8 : nav.x < 40 && nav.width < 220), '탐색 위치');
    const graphBox = await chart.boundingBox();
    const storage = await text('스토리지').boundingBox();
    assert.ok(
      graphBox &&
        storage &&
        (width >= 920 ? storage.x > graphBox.x + graphBox.width : storage.y > graphBox.y),
      '열 배치',
    );
    assert.equal(
      await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
      true,
      '가로 넘침',
    );
    await save('overview');
    await chart.tap();
    const unpin = page.getByRole('button', { name: /고정 해제$/ });
    assert.ok((await unpin.boundingBox()).height >= 44);
    await unpin.tap();
    await text('최근 5분').waitFor();
    await label('다크 모드').tap();
    await label('라이트 모드').waitFor();
    await save('dark');
    const all = label('컨테이너 전체 보기');
    assert.ok((await all.boundingBox()).height >= 44);
    await all.tap();
    await page.getByRole('button', { name: /^Docker .*서버 전환$/ }).waitFor();
    await label('컨테이너 검색').fill('IMMICH');
    const immich = page.getByRole('button', { name: /^immich-server.*실행 중/ });
    assert.equal(await immich.getAttribute('aria-expanded'), 'false');
    await immich.tap();
    await text('데모 · 읽기 전용').waitFor();
    assert.equal(await immich.getAttribute('aria-expanded'), 'true');
    assert.equal(await page.getByRole('button', { name: /^home-assistant/ }).count(), 0);
    await save('docker');
    await immich.tap();
    assert.equal(await immich.getAttribute('aria-expanded'), 'false');
    await label('검색어 지우기').tap();
    await page.getByRole('button', { name: /미실행\s*1/ }).tap();
    await page.getByRole('button', { name: /^jellyfin.*중지됨/ }).waitFor();
    assert.equal(await immich.count(), 0);
    await page.getByRole('tab', { name: '서버', exact: true }).tap();
    await page.getByRole('button', { name: '서버 추가', exact: true }).last().tap();
    await label('에이전트 주소').waitFor();
    await save('form');
    await text('연결하고 저장').tap();
    await text('서버 이름과 접근 토큰을 입력해 주세요.').waitFor();
    assert.deepEqual(errors, []);
    console.log('PASS React Native Web', width, height);
  } catch (e) {
    console.error(width, height, errors);
    await save('failure');
    throw e;
  } finally {
    await page.close();
  }
}
async function main() {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });
  try {
    for (const [width, height] of [
      [390, 844],
      [820, 1180],
      [1194, 834],
    ]) {
      try {
        await inspect(browser, width, height);
      } catch (error) {
        console.error(error);
        process.exitCode = 1;
      }
    }
  } finally {
    await browser.close();
  }
}
main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
