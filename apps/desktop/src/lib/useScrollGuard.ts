import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { applyAnchor, captureAnchor, describeElement, trustedAnchor, type AnchorSnapshot } from "./scrollAnchor";
import { recordScroll } from "./scrollDiagnostics";

/** 스크롤 관련 사용자 입력(휠 · 키 · 터치 · 스크롤바) 뒤 이 시간 동안 일어나는 스크롤은 사용자가 한 것으로 봅니다(관성 스크롤 포함). */
const USER_WINDOW_MS = 700;
/** 휠 · 터치 · 키 입력 직후에는 위치 보정을 건너뜁니다(스크롤 도중에 scrollTop을 쓰면 관성 스크롤이 끊깁니다). */
const TOUCH_WINDOW_MS = 160;
/** 내용이 줄어든 채로 이보다 오래 있으면 원래 위치를 포기하고 지금 위치를 받아들입니다. */
const GIVE_UP_MS = 15_000;
/** 이보다 아래에 있다가 사용자 입력 없이 맨 위로 튄 것만 되돌립니다. */
const RESET_FROM_PX = 120;
/**
 * 맨 위로 튄 것을 되돌리는 것은 내용이 바뀌는 순간(React 갱신 · 크기 변화)과 겹칠 때만 합니다. WebKit은 스크롤바를 끄는 동작을 페이지에 알려 주지 않을 수
 * 있어서, 이 조건이 없으면 사용자가 스크롤바를 맨 위로 끌어도 되돌려 버립니다.
 */
const CONTENT_WINDOW_MS = 200;
/** 사용자 입력 없이 이만큼 이상 위로 끌려가면 진단 기록을 남깁니다. */
const JUMP_LOG_PX = 80;
/** React가 화면을 바꾸는 사이에 scrollTop이 이만큼 이상 떨어졌는데 내용은 충분히 길다면, 레이아웃이 도중에 계산되며 브라우저가 위치를 잃은 것으로 보고 되돌립니다. */
const COMMIT_DROP_PX = 40;
/** 위치 보정이 이만큼 이상 움직였을 때만 진단 기록을 남깁니다. */
const SHIFT_LOG_PX = 4;

interface Guard {
  /** 사용자가 마지막으로 둔 위치 */
  desired: number;
  /** 마지막으로 본 scrollHeight(줄어듦을 알아채기 위해) */
  lastHeight: number;
  /** 사용자 입력으로 보는 시간의 끝(performance.now 기준) */
  userUntil: number;
  /** 휠 · 터치 · 키 입력 직후 위치 보정을 건너뛰는 시간의 끝 */
  touchUntil: number;
  /** 마지막 사용자 입력 시각(진단용) */
  lastUserAt: number;
  /** 이 훅이 scrollTop을 직접 쓴 시각(그 직후의 scroll 이벤트를 "튐"으로 기록하지 않기 위해) */
  ownWriteAt: number;
  /** 마지막으로 내용이 바뀐 시각(React 갱신 · 크기 변화 · 자식 추가/제거) */
  contentAt: number;
  /** 내용이 줄어 위치가 끌려 올라간 상태: 내용이 다시 늘어나면 desired로 돌려놓습니다. */
  holding: boolean;
  holdSince: number;
  key: string;
  memory: Map<string, number>;
}

/** 화면이 바뀌기 직전 · 직후에 React 쪽(ScrollAnchor)이 부르는 위치 보정 창구 */
export interface AnchorApi {
  capture: () => AnchorSnapshot | null;
  restore: (snapshot: AnchorSnapshot | null) => void;
  /** 가드가 scrollTop을 직접 옮긴 뒤(화면이 바뀐 때 등) 기준 요소를 지금 위치로 다시 기억합니다. */
  refresh: () => void;
}

/**
 * 스크롤 영역의 위치를 지킵니다. 갱신 때 사용자가 하지 않은 일로 보던 내용이 움직이는 것을 막습니다.
 * - 보던 내용 위쪽의 높이가 바뀌면(WebKit에는 scroll anchoring이 없습니다) 같은 자리에 있도록 scrollTop을 함께 옮깁니다.
 * - 내용이 줄어 브라우저가 위치를 끌어올렸다면, 내용이 다시 늘어났을 때 사용자가 두었던 위치로 되돌립니다.
 * - 사용자 입력 없이 맨 위로 튀면 되돌립니다.
 * - 화면(viewKey: 서버 · 페이지 · 컨테이너)이 바뀌면 그 화면에서 마지막으로 보던 위치로(처음이면 맨 위로) 옮깁니다.
 * - 튀는 일이 일어나면 숫자만 담은 진단 기록을 남깁니다(scrollDiagnostics).
 * 돌려주는 ref는 `<ScrollAnchor api={…}>`에 넘깁니다(React가 화면을 바꾸는 순간에 정확히 보정하기 위해).
 */
export function useScrollGuard(ref: RefObject<HTMLElement | null>, viewKey: string): RefObject<AnchorApi | null> {
  const state = useRef<Guard>({ desired: 0, lastHeight: 0, userUntil: 0, touchUntil: 0, lastUserAt: 0, ownWriteAt: 0, contentAt: 0, holding: false, holdSince: 0, key: viewKey, memory: new Map() });
  const api = useRef<AnchorApi | null>(null);

  useLayoutEffect(() => {
    const element = ref.current;
    const guard = state.current;
    if (!element) return;
    if (guard.key !== viewKey) {
      guard.memory.set(guard.key, guard.desired);
      guard.key = viewKey;
      guard.desired = guard.memory.get(viewKey) ?? 0;
    }
    guard.holding = false;
    const target = Math.min(guard.desired, Math.max(0, element.scrollHeight - element.clientHeight));
    if (Math.abs(element.scrollTop - target) > 1) { element.scrollTop = target; guard.ownWriteAt = performance.now(); }
    guard.lastHeight = element.scrollHeight;
    // 새 화면의 내용이 아직 짧아 원래 위치까지 못 가면, 내용이 채워질 때까지 기억해 둡니다.
    if (target < guard.desired - 1) { guard.holding = true; guard.holdSince = performance.now(); }
    // 위치를 옮겼으니 기준 요소도 새 위치 기준으로 다시 기억합니다(옛 위치 기준이 남아 있으면 되돌려 버립니다).
    api.current?.refresh();
  }, [ref, viewKey]);

  useEffect(() => {
    const element = ref.current;
    const guard = state.current;
    if (!element) return;
    guard.lastHeight = element.scrollHeight;
    const now = () => performance.now();
    const maxTop = () => Math.max(0, element.scrollHeight - element.clientHeight);
    const userActive = () => now() < guard.userUntil;
    const touching = () => now() < guard.touchUntil;
    const markUser = (ms = USER_WINDOW_MS) => { const t = now(); guard.lastUserAt = t; guard.userUntil = Math.max(guard.userUntil, t + ms); guard.touchUntil = Math.max(guard.touchUntil, t + TOUCH_WINDOW_MS); };
    const view = () => { const [, page = "", detail = ""] = guard.key.split("|"); return detail ? `${page}/detail` : page; };
    let dragging = false;
    let lastTop = element.scrollTop;

    // ── 위치 보정 ───────────────────────────────────────────────────────
    // 평소에 "지금 기준 요소와 그 위치"를 기억해 두고(스크롤할 때마다 갱신), 내용 크기가 바뀌면 그 요소가 움직인 만큼 따라갑니다.
    let anchor: AnchorSnapshot | null = null;
    let anchorFrame = 0;
    const refreshAnchor = () => { anchor = captureAnchor(element); };
    const scheduleAnchor = () => { if (!anchorFrame) anchorFrame = requestAnimationFrame(() => { anchorFrame = 0; refreshAnchor(); }); };
    /**
     * React가 화면을 바꾸는 동안(같은 자바스크립트 실행 안에서) 사용자 입력이 있을 수 없는데 scrollTop이 크게 떨어졌고 내용은 여전히 충분히 길다면,
     * 레이아웃이 중간 상태(옛 내용은 치워졌고 새 내용은 아직 안 들어옴)에서 계산되어 WebKit이 위치를 잃은 것입니다. 원래 위치로 되돌립니다.
     */
    const undoCommitDrop = (snapshot: AnchorSnapshot | null): boolean => {
      if (!snapshot || guard.holding) return false;
      const now = element.scrollTop;
      if (snapshot.scrollTop - now < COMMIT_DROP_PX || maxTop() < snapshot.scrollTop - 1) return false;
      element.scrollTop = snapshot.scrollTop;
      guard.ownWriteAt = performance.now();
      recordScroll({ kind: "drop", view: view(), from: Math.round(snapshot.scrollTop), to: Math.round(now), sh0: snapshot.scrollHeight, sh1: element.scrollHeight, ch: element.clientHeight });
      return true;
    };
    const compensate = (snapshot: AnchorSnapshot | null, via: "commit" | "resize"): boolean => {
      // 내용이 줄어 위치를 기억해 둔 중이거나, 사용자가 스크롤하는 중이면 건드리지 않습니다.
      if (!snapshot || guard.holding || dragging || touching()) return false;
      const before = element.scrollTop;
      const moved = applyAnchor(element, snapshot);
      if (moved === 0) return false;
      guard.ownWriteAt = now();
      // 보던 자리는 그대로이므로 돌아갈 위치(desired)도 같은 만큼 옮기고, 높이 변화는 "줄어듦"으로 오해하지 않게 새로 기억합니다.
      guard.desired = element.scrollTop;
      guard.lastHeight = element.scrollHeight;
      lastTop = element.scrollTop;
      if (Math.abs(moved) >= SHIFT_LOG_PX) recordScroll({ kind: "shift", via, view: view(), moved: Math.round(moved), from: Math.round(before), to: Math.round(element.scrollTop), sh: element.scrollHeight, ch: element.clientHeight, el: describeElement(trustedAnchor(element, snapshot)) });
      return true;
    };
    api.current = {
      capture: () => captureAnchor(element),
      restore: (snapshot) => {
        if (undoCommitDrop(snapshot)) { guard.desired = element.scrollTop; lastTop = element.scrollTop; }
        compensate(snapshot, "commit");
        refreshAnchor();
      },
      refresh: refreshAnchor,
    };
    refreshAnchor();

    // ── 내용이 사라졌다 돌아오는 경우 ────────────────────────────────────
    const hold = (why: string, from: number, to: number, before: number, after: number) => {
      if (guard.holding) return;
      guard.holding = true; guard.holdSince = now();
      recordScroll({ kind: "collapse", why, view: view(), desired: Math.round(guard.desired), from: Math.round(from), to: Math.round(to), h0: before, h1: after, ch: element.clientHeight, userAgo: Math.round(now() - guard.lastUserAt) });
    };
    const release = (how: "restore" | "giveup") => {
      if (!guard.holding) return;
      guard.holding = false;
      recordScroll({ kind: how, view: view(), ms: Math.round(now() - guard.holdSince), top: Math.round(element.scrollTop), desired: Math.round(guard.desired) });
    };
    /** 내용 크기가 바뀐 뒤: 줄어서 위치가 끌려 올라갔다면 기억해 두고, 늘어나면 원래 위치로 돌려놓습니다. */
    const settle = () => {
      guard.contentAt = now();
      // React 갱신을 거치지 않은 크기 변화(자식 컴포넌트 안의 상태 등)도 기준 요소를 따라갑니다.
      compensate(anchor, "resize");
      const height = element.scrollHeight;
      if (height < guard.lastHeight - 1 && element.scrollTop < guard.desired - 1 && !userActive() && !dragging) hold("resize", guard.desired, element.scrollTop, guard.lastHeight, height);
      guard.lastHeight = height;
      if (guard.holding) {
        if (userActive() || dragging) release("restore");
        else if (now() - guard.holdSince > GIVE_UP_MS) { guard.desired = element.scrollTop; release("giveup"); }
        else {
          const target = Math.min(guard.desired, maxTop());
          if (element.scrollTop < target - 1) { element.scrollTop = target; guard.ownWriteAt = now(); }
          if (target >= guard.desired - 1) release("restore");
        }
      }
      refreshAnchor();
    };

    const onScroll = () => {
      const top = element.scrollTop;
      const height = element.scrollHeight;
      const previous = lastTop;
      lastTop = top;
      scheduleAnchor();
      const own = now() - guard.ownWriteAt < 80;
      if (userActive() || dragging) { guard.desired = top; if (guard.holding) release("restore"); guard.lastHeight = height; return; }
      if (guard.holding) return;
      // 내용이 줄어서 브라우저가 위치를 끌어올린 경우: 사용자의 이동이 아니므로 기억해 둔 위치를 지킵니다.
      if (height < guard.lastHeight - 1 && top < guard.desired - 1) { const before = guard.lastHeight; guard.lastHeight = height; hold("scroll", guard.desired, top, before, height); return; }
      // 사용자 입력 없이 내용이 바뀌는 순간에 맨 위로 튄 경우
      if (top < 4 && guard.desired > RESET_FROM_PX && now() - guard.contentAt < CONTENT_WINDOW_MS) {
        recordScroll({ kind: "revert", view: view(), from: Math.round(guard.desired), to: Math.round(top), sh: height, ch: element.clientHeight, userAgo: Math.round(now() - guard.lastUserAt) });
        element.scrollTop = Math.min(guard.desired, maxTop()); guard.ownWriteAt = now();
        return;
      }
      // 사용자 입력 없이 위로 크게 움직였는데 내용은 줄지 않았다면 원인을 알 수 있게 남깁니다.
      if (!own && previous - top >= JUMP_LOG_PX) recordScroll({ kind: "jump", view: view(), from: Math.round(previous), to: Math.round(top), sh: height, h0: guard.lastHeight, ch: element.clientHeight, userAgo: Math.round(now() - guard.lastUserAt) });
      guard.desired = top;
      guard.lastHeight = height;
    };

    const onWheel = () => markUser();
    const onKey = () => markUser();
    const onTouch = () => markUser();
    const onMouseDown = (event: MouseEvent) => { if (event.target === element) { dragging = true; markUser(); } };
    const onMouseUp = () => { if (dragging) { dragging = false; markUser(); } };

    element.addEventListener("scroll", onScroll, { passive: true });
    element.addEventListener("wheel", onWheel, { passive: true });
    element.addEventListener("touchstart", onTouch, { passive: true });
    element.addEventListener("touchmove", onTouch, { passive: true });
    element.addEventListener("mousedown", onMouseDown);
    window.addEventListener("keydown", onKey);
    window.addEventListener("mouseup", onMouseUp);

    // 내용(.content)은 화면에 따라 바뀌므로 자식이 바뀔 때마다 다시 관찰합니다.
    const resize = new ResizeObserver(() => settle());
    const observeChildren = () => { resize.disconnect(); resize.observe(element); for (const child of Array.from(element.children)) resize.observe(child); };
    observeChildren();
    const mutation = new MutationObserver(() => { observeChildren(); settle(); });
    mutation.observe(element, { childList: true });
    // 안쪽 어디서든 요소가 들어오고 나가는 순간을 기억해 둡니다(맨 위로 튄 것을 되돌릴지 정하는 데 씁니다).
    const contentWatch = new MutationObserver(() => { guard.contentAt = now(); });
    contentWatch.observe(element, { childList: true, subtree: true });

    return () => {
      api.current = null;
      if (anchorFrame) cancelAnimationFrame(anchorFrame);
      element.removeEventListener("scroll", onScroll);
      element.removeEventListener("wheel", onWheel);
      element.removeEventListener("touchstart", onTouch);
      element.removeEventListener("touchmove", onTouch);
      element.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mouseup", onMouseUp);
      resize.disconnect();
      mutation.disconnect();
      contentWatch.disconnect();
    };
  }, [ref]);

  return api;
}
