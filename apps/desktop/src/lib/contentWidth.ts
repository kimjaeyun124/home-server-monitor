import { useLayoutEffect, useState, type RefObject } from "react";

/**
 * 폭에 따라 칸 수를 바꾸는 배치(app.css의 `.main-scroll.cw-le-N` · `.main-scroll.cw-ge-N`)의 기준.
 *
 * 예전에는 CSS 컨테이너 쿼리(`@container`)로 했지만, 맥 앱의 WebKit은 컨테이너 쿼리를 계산하려고 렌더 트리가 덜 만들어진 상태에서 레이아웃을
 * 끼워 넣고, 그 사이에 스크롤 영역의 위치가 0으로 날아갑니다(데이터가 갱신될 때마다 일어났습니다: 실제 앱에서 70초에 18번 재현, 컨테이너 쿼리를 끄면 0번).
 * 그래서 스크롤 영역의 폭(= `.content`의 안쪽 폭, 좌우 여백 24px씩을 뺀 값)을 이 훅이 재서 같은 임계값의 클래스를 붙입니다.
 * 스크롤바가 자리를 차지하는 설정에서는 `clientWidth`가 그만큼 줄어드는 것까지 컨테이너 쿼리와 같게 반영됩니다.
 */
export const CONTENT_PADDING_X = 48;
/** `폭 ≤ N`일 때 `cw-le-N`, `폭 ≥ N`일 때 `cw-ge-N` 클래스가 붙는 임계값(px). app.css에서 쓰는 값과 같아야 합니다. */
export const WIDTH_AT_MOST = [420, 700, 740, 760, 800, 900, 1140] as const;
export const WIDTH_AT_LEAST = [1500] as const;

/** 현재 폭에 맞춰 클래스를 붙이고 뗍니다(바뀐 것만 건드립니다). */
export function applyContentWidthClasses(element: HTMLElement): number {
  const width = element.clientWidth - CONTENT_PADDING_X;
  for (const limit of WIDTH_AT_MOST) { const name = `cw-le-${limit}`; const on = width <= limit; if (element.classList.contains(name) !== on) element.classList.toggle(name, on); }
  for (const limit of WIDTH_AT_LEAST) { const name = `cw-ge-${limit}`; const on = width >= limit; if (element.classList.contains(name) !== on) element.classList.toggle(name, on); }
  return width;
}

/** 첫 화면을 그리기 전에 클래스를 붙이고(레이아웃 효과), 이후 폭이 바뀔 때마다 갱신합니다. */
export function useContentWidth(ref: RefObject<HTMLElement | null>): boolean {
  const [stackedDocker, setStackedDocker] = useState(false);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const measure = () => setStackedDocker(applyContentWidthClasses(element) <= 900);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);
  return stackedDocker;
}
