import { useCallback, useEffect, useState } from 'react';
import { AppState } from 'react-native';
import { getHistory, getSnapshot, type Profile, type Sample, type Snapshot } from './agent';

export function useMonitor(profile: Profile) {
  const [data, setData] = useState<Snapshot | null>(null);
  const [samples, setSamples] = useState<Sample[]>([]);
  const [error, setError] = useState('');
  const [refreshing, setRefreshing] = useState(true);
  const [revision, setRevision] = useState(0);
  const refresh = useCallback(() => setRevision((v) => v + 1), []);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let current: AbortController | undefined;
    let foreground = false;
    function stop() {
      clearTimeout(timer);
      current?.abort();
      current = undefined;
    }
    async function poll(initial: boolean) {
      const cycle = new AbortController();
      current = cycle;
      if (initial) {
        setRefreshing(true);
        void getHistory(profile, cycle.signal)
          .then((points) => {
            if (!cycle.signal.aborted && current === cycle && points.length)
              setSamples((existing) => {
                const byTime = new Map(points.map((p) => [p.timestamp, p]));
                existing.forEach((p) => byTime.set(p.timestamp, p));
                return [...byTime.values()]
                  .sort((a, b) => Date.parse(a.timestamp) - Date.parse(b.timestamp))
                  .slice(-600);
              });
          })
          .catch(() => {});
      }
      try {
        const next = await getSnapshot(profile, cycle.signal);
        if (cycle.signal.aborted) return;
        const time = Date.parse(next.collectedAt);
        if (Date.now() - time > 30000)
          throw new Error('최근 측정값이 도착하지 않았습니다. 에이전트 상태를 확인해 주세요.');
        setData(next);
        setError('');
        setSamples((previous) => {
          // 기록은 시간순입니다. 양 끝에서 만료·중복 구간만 찾아 한 번 복사합니다.
          let end = previous.length;
          while (end > 0 && Date.parse(previous[end - 1].timestamp) >= time) end--;
          let start = Math.max(0, end - 599);
          while (start < end && Date.parse(previous[start].timestamp) < time - 300000) start++;
          const samples = previous.slice(start, end);
          samples.push({
            timestamp: next.collectedAt,
            cpuPercent: next.system.cpu.usagePercent,
            memoryPercent: next.system.memory.usagePercent,
          });
          return samples;
        });
      } catch (e) {
        if (!cycle.signal.aborted) setError(e instanceof Error ? e.message : '연결 실패');
      } finally {
        if (!cycle.signal.aborted && foreground) {
          setRefreshing(false);
          timer = setTimeout(() => {
            cycle.abort();
            void poll(false);
          }, 5000);
        }
      }
    }
    function update(active: boolean) {
      if (active === foreground) return;
      foreground = active;
      stop();
      if (active) void poll(true);
    }
    update(AppState.currentState === 'active' || AppState.currentState == null);
    const sub = AppState.addEventListener('change', (state) => update(state === 'active'));
    return () => {
      foreground = false;
      stop();
      sub.remove();
    };
  }, [profile, revision]);
  return { data, samples, error, refreshing, refresh };
}
