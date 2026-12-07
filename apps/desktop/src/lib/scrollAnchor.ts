/**
 * 스크롤 위치 보정(scroll anchoring).
 *
 * Safari/WKWebView(맥 앱의 화면)에는 이 기능이 없어서, 보고 있는 내용 "위쪽"의 높이가 바뀌면(예: 목록 위 "리소스 사용 상위"의 줄 수가
 * 갱신 때마다 달라지거나, 연결 끊김 배너가 나타났다 사라질 때) 보던 내용이 통째로 밀립니다. 스크롤 위치(scrollTop)는 그대로인데
 * 내용이 움직이니 사용자에게는 "새로고침될 때마다 화면이 튄다"로 보입니다.
 *
 * 여기서는 화면 맨 위에 걸린 요소(기준)의 위치를 기억해 두었다가, 내용이 바뀐 뒤 그 요소가 움직인 만큼 scrollTop을 옮겨 같은 자리에
 * 있게 합니다.
 * - 기준은 가장 안쪽 요소(예: 표의 한 줄 안의 칸)부터 바깥쪽 요소(줄 → 표 → 구역 → 페이지)까지 길 전체를 기억하고, 그중 "길 전체가 그대로인" 가장 안쪽 요소를 씁니다.
 * - 줄이 다시 정렬되는 목록에서는 줄이 움직일 때마다 화면이 그 줄을 따라가면 안 됩니다. 그래서 길의 어느 한 곳이라도 부모가 바뀌었거나 원래 이웃(앞 · 뒤 형제)과의
 *   앞뒤 관계가 뒤집혔다면(줄이 다른 줄을 건너 옮겨 감) 그 아래 요소들은 믿지 않고, 아직 그대로인 바깥 요소(예: 표 자체)를 기준으로 삼습니다. 줄 순서만 바뀌면 표는
 *   그대로이니 화면도 그대로입니다. 위쪽에 새 요소(배너 등)가 끼어들거나 사라지는 것은 이웃의 앞뒤 관계를 뒤집지 않으므로 믿을 수 있고, 바로 그 변화를 보정합니다.
 */

/** 기준 요소와 그 요소의 위치(스크롤 영역 맨 위 기준, px) · 기억할 때의 부모와 앞 · 뒤 형제 */
export interface AnchorPoint { el: Element; top: number; parent: Element | null; prev: Element | null; next: Element | null }
/**
 * 화면이 바뀌기 직전의 상태: 기준 요소들(가장 안쪽 요소부터 바깥쪽 요소 순서, 앞에서부터 처음으로 믿을 수 있는 요소를 씁니다)과
 * 그때의 scrollTop · scrollHeight(바뀐 직후에 scrollTop이 사용자 입력 없이 떨어졌는지 알아보려고)
 */
export interface AnchorSnapshot { points: AnchorPoint[]; scrollTop: number; scrollHeight: number }

/** 이보다 작은 움직임은 무시합니다(서브픽셀 흔들림). */
const EPSILON = 0.5;
const MAX_DEPTH = 40;

const rendered = (el: Element) => el.getClientRects().length > 0;

/**
 * 지금 화면 맨 위에 걸린 요소를 기준으로 기억합니다. 맨 위(scrollTop ≤ 1)에서는 기억하지 않습니다 —
 * 새 내용은 위에서 아래로 밀어내는 것이 자연스럽습니다(브라우저의 scroll anchoring도 같습니다).
 */
export function captureAnchor(scroller: HTMLElement): AnchorSnapshot | null {
  if (scroller.scrollTop <= 1) return null;
  const viewTop = scroller.getBoundingClientRect().top;
  const firstBelowTop = (parent: Element): Element | null => {
    for (const child of Array.from(parent.children)) {
      // 흐름 밖에 있는 요소(position: absolute · fixed, 예: 화면에는 안 보이는 sr-only 제목)는 스크롤 영역 안의 내용과 함께 움직이지 않을 수 있어 기준이 될 수 없습니다.
      const position = getComputedStyle(child).position;
      if (position === "absolute" || position === "fixed") continue;
      const rect = child.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue; // 그려지지 않는 요소(display: none)
      if (rect.bottom <= viewTop + EPSILON) continue; // 통째로 화면 위쪽에 있음
      return child;
    }
    return null;
  };
  const chain: Element[] = [];
  let node = firstBelowTop(scroller);
  for (let depth = 0; node && depth < MAX_DEPTH; depth += 1) {
    chain.push(node);
    // 위쪽 가장자리가 화면 안에 있으면 충분히 구체적입니다. 걸쳐 있으면 안쪽으로 들어가 더 구체적인 요소를 찾습니다.
    if (node.getBoundingClientRect().top >= viewTop - EPSILON) break;
    node = firstBelowTop(node);
  }
  if (!chain.length) return null;
  const points = chain.reverse().map((el) => ({ el, top: el.getBoundingClientRect().top - viewTop, parent: el.parentElement, prev: el.previousElementSibling, next: el.nextElementSibling }));
  return { points, scrollTop: scroller.scrollTop, scrollHeight: scroller.scrollHeight };
}

/**
 * 원래 앞 · 뒤 이웃이 아직 같은 부모 안에 있다면 여전히 앞 · 뒤에 있어야 합니다(다른 줄을 건너 옮겨 갔다면 믿지 않습니다).
 * 이웃이 사라졌거나 새 요소가 끼어든 것은 상관없습니다.
 */
function keepsOrder(point: AnchorPoint): boolean {
  const { el, parent, prev, next } = point;
  const precedes = (other: Element) => !!(other.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING);
  if (prev && prev.isConnected && prev.parentElement === parent && !precedes(prev)) return false;
  if (next && next.isConnected && next.parentElement === parent && precedes(next)) return false;
  return true;
}

/** 기억해 둘 때와 같은 부모 안에, 이웃과의 앞뒤 관계도 그대로 아직 그려져 있어야 믿을 수 있습니다. */
const unchanged = (scroller: HTMLElement, point: AnchorPoint) =>
  point.el.isConnected && scroller.contains(point.el) && point.el.parentElement === point.parent && rendered(point.el) && keepsOrder(point);

/** 길(바깥 요소 → 안쪽 요소)을 따라가며 계속 그대로인 가장 안쪽 요소. 한 곳이라도 자리가 바뀌었으면 그 아래는 믿지 않습니다. */
function pickAnchor(scroller: HTMLElement, snapshot: AnchorSnapshot | null): AnchorPoint | undefined {
  if (!snapshot) return undefined;
  let picked: AnchorPoint | undefined;
  for (let index = snapshot.points.length - 1; index >= 0; index -= 1) {
    if (!unchanged(scroller, snapshot.points[index])) break;
    picked = snapshot.points[index];
  }
  return picked;
}

/** 기준 요소가 움직인 만큼 scrollTop을 옮깁니다. 실제로 옮긴 양(px)을 돌려줍니다(옮길 수 없으면 0). */
export function applyAnchor(scroller: HTMLElement, snapshot: AnchorSnapshot | null): number {
  const point = pickAnchor(scroller, snapshot);
  if (!point) return 0;
  const viewTop = scroller.getBoundingClientRect().top;
  const delta = point.el.getBoundingClientRect().top - viewTop - point.top;
  if (Math.abs(delta) < EPSILON) return 0;
  const before = scroller.scrollTop;
  scroller.scrollTop = before + delta;
  return scroller.scrollTop - before;
}

/** 기준 요소를 사람이 알아볼 수 있게(진단 기록용) */
export function describeElement(el: Element | undefined): string {
  if (!el) return "-";
  const tag = el.tagName.toLowerCase();
  const className = typeof el.className === "string" ? el.className.trim().split(/\s+/).slice(0, 2).join(".") : "";
  return className ? `${tag}.${className}` : tag;
}

/** 지금 기준으로 쓰이는 요소(진단 기록용) */
export function trustedAnchor(scroller: HTMLElement, snapshot: AnchorSnapshot | null): Element | undefined {
  return pickAnchor(scroller, snapshot)?.el;
}
