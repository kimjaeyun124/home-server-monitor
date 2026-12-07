import { Component, type ReactNode, type RefObject } from "react";
import type { AnchorSnapshot } from "../lib/scrollAnchor";
import type { AnchorApi } from "../lib/useScrollGuard";

interface ScrollAnchorProps {
  api: RefObject<AnchorApi | null>;
  children?: ReactNode;
}

/**
 * React가 화면을 바꾸기 직전(getSnapshotBeforeUpdate)에 보고 있던 기준 요소의 위치를 기억하고, 바꾼 직후(그리기 전)
 * 그 요소가 움직인 만큼 스크롤을 옮깁니다. 그래서 갱신 때 보던 내용 위쪽의 높이가 바뀌어도 화면이 한 번도 튀지 않습니다.
 * DOM에 요소를 더하지 않으며 자식을 그대로 돌려줍니다.
 */
export class ScrollAnchor extends Component<ScrollAnchorProps, object, AnchorSnapshot | null> {
  getSnapshotBeforeUpdate(): AnchorSnapshot | null {
    return this.props.api.current?.capture() ?? null;
  }

  componentDidUpdate(_previous: ScrollAnchorProps, _state: object, snapshot?: AnchorSnapshot | null): void {
    this.props.api.current?.restore(snapshot ?? null);
  }

  render(): ReactNode {
    return this.props.children;
  }
}
