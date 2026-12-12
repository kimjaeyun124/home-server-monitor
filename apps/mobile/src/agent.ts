import { fetch } from 'expo/fetch';
import { z } from 'zod';
import type { ContainerAction } from '../../desktop/src/types';

export type { ContainerAction };
export type Profile = { id: string; name: string; address: string; token: string };
const number = z.number().nullish();
const container = z.object({
  id: z.string().min(1),
  name: z.string(),
  image: z.string(),
  state: z.string(),
  status: z.string(),
  cpuPercent: number,
  memoryBytes: number,
  health: z.string().nullish(),
  ports: z.array(z.object({ hostPort: number, containerPort: number, protocol: z.string() })).nullish(),
});
const snapshot = z.object({
  collectedAt: z.iso.datetime({ offset: true }),
  system: z.object({
    hostname: z.string().nullish(),
    operatingSystem: z.string().nullish(),
    uptimeSeconds: number,
    cpu: z.object({ usagePercent: number, temperatureCelsius: number, logicalCores: number }),
    memory: z.object({ usedBytes: number, totalBytes: number, usagePercent: number }),
    disks: z
      .array(
        z.object({
          device: z.string(),
          mountpoint: z.string(),
          usedBytes: number,
          totalBytes: number,
          usagePercent: number,
        }),
      )
      .nullable(),
    networks: z
      .array(
        z.object({
          name: z.string(),
          isUp: z.boolean(),
          receiveBytesPerSecond: number,
          sendBytesPerSecond: number,
        }),
      )
      .nullable(),
  }),
  docker: z.object({
    available: z.boolean(),
    controlEnabled: z.boolean().optional(),
    containers: z.array(container).nullable(),
  }),
});
const history = z.object({
  points: z
    .array(
      z.object({ timestamp: z.iso.datetime({ offset: true }), cpuPercent: number, memoryPercent: number }),
    )
    .nullable(),
});
export type Snapshot = z.infer<typeof snapshot>;
export type Container = z.infer<typeof container>;
export type Sample = NonNullable<z.infer<typeof history>['points']>[number];

export function normalizeAddress(input: string) {
  let url: URL;
  try {
    url = new URL(input.trim());
  } catch {
    throw new Error('https://로 시작하는 에이전트 주소를 입력해 주세요.');
  }
  if (url.protocol !== 'https:' || !url.hostname || url.username || url.password || url.search || url.hash) {
    throw new Error('사용자 정보나 쿼리 문자열이 없는 HTTPS 주소를 입력해 주세요.');
  }
  return url.toString().replace(/\/+$/, '');
}

async function request(profile: Profile, path: string, method: 'GET' | 'POST', signal?: AbortSignal) {
  const controller = new AbortController();
  const cancel = () => controller.abort();
  signal?.addEventListener('abort', cancel);
  if (signal?.aborted) cancel();
  const timer = setTimeout(cancel, method === 'POST' ? 150000 : 12000);
  try {
    const response = await fetch(profile.address + path, {
      method,
      signal: controller.signal,
      redirect: 'error',
      credentials: 'omit',
      headers: { Authorization: 'Bearer ' + profile.token, Accept: 'application/json' },
    });
    if (!response.ok) {
      const messages: Record<number, string> = {
        401: '인증에 실패했습니다. 서버의 접근 토큰을 확인해 주세요.',
        403: '서버가 작업을 허용하지 않습니다. 에이전트와 Docker 프록시 권한을 확인해 주세요.',
        404: '서버에서 요청한 항목을 찾을 수 없습니다.',
        409: '컨테이너 상태가 변경됐거나 다른 작업이 진행 중입니다.',
        429: '요청이 많습니다. 잠시 후 다시 시도해 주세요.',
        504: '작업 시간이 초과됐습니다. 다시 실행하기 전에 컨테이너 상태를 확인해 주세요.',
      };
      throw new AgentError(
        messages[response.status] ?? '서버가 요청을 처리하지 못했습니다 (HTTP ' + response.status + ').',
      );
    }
    return await response.json();
  } catch (error) {
    if (error instanceof AgentError) throw error;
    if (controller.signal.aborted) throw new Error('요청 시간이 초과됐거나 연결이 종료됐습니다.');
    throw new Error('에이전트에 연결할 수 없습니다. 주소, 네트워크 및 HTTPS 인증서를 확인해 주세요.');
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener('abort', cancel);
  }
}
class AgentError extends Error {}
export async function getSnapshot(profile: Profile, signal?: AbortSignal) {
  const result = snapshot.safeParse(await request(profile, '/api/v1/system/snapshot', 'GET', signal));
  if (!result.success) throw new Error('홈서버 에이전트의 스냅샷 형식을 확인해 주세요.');
  return result.data;
}
export async function getHistory(profile: Profile, signal?: AbortSignal) {
  const result = history.safeParse(await request(profile, '/api/v1/history?range=5m', 'GET', signal));
  if (!result.success) throw new Error('측정 기록을 읽을 수 없습니다.');
  return result.data.points ?? [];
}
const pendingActions = new Set<string>();
export async function control(profile: Profile, id: string, action: ContainerAction) {
  const target = JSON.stringify([profile.address, id]);
  if (pendingActions.has(target)) throw new Error('이 컨테이너에 요청한 작업이 진행 중입니다.');
  pendingActions.add(target);
  try {
    // Leaving the screen cannot undo an operation already accepted by the agent.
    const result = await request(
      profile,
      '/api/v1/docker/containers/' + encodeURIComponent(id) + '/' + action,
      'POST',
    );
    if (result?.ok !== true)
      throw new Error('작업 완료를 확인할 수 없습니다. 컨테이너 상태를 다시 확인해 주세요.');
  } finally {
    pendingActions.delete(target);
  }
}
