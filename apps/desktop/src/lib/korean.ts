/** 받침으로 끝나는 말인지(한글 음절 · 숫자 · 영문 철자 읽기 기준). 서버 이름처럼 사용자가 정한 이름 뒤에 붙일 조사를 고르는 데 씁니다. */
function endsWithBatchim(word: string): boolean {
  const last = word.trim().slice(-1);
  if (!last) return false;
  const code = last.charCodeAt(0);
  if (code >= 0xac00 && code <= 0xd7a3) return (code - 0xac00) % 28 !== 0;
  // 숫자: 영 · 일 · 삼 · 육 · 칠 · 팔 에 받침이 있습니다.
  if (/[0-9]/.test(last)) return "013678".includes(last);
  // 영문: 엘 · 엠 · 엔 · 알 에 받침이 있습니다.
  if (/[A-Za-z]/.test(last)) return "lmnr".includes(last.toLowerCase());
  return false;
}

/** `G10` → `G10을`, `NAS` → `NAS를` */
export const eulReul = (word: string) => `${word}${endsWithBatchim(word) ? "을" : "를"}`;
/** `G10` → `G10이`, `NAS` → `NAS가` */
export const iGa = (word: string) => `${word}${endsWithBatchim(word) ? "이" : "가"}`;
