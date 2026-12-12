import type { Sample, Snapshot, Container } from './agent';

const GiB = 1024 ** 3;
const MiB = 1024 ** 2;

// No address, token or saved profile. Preview samples never enter the agent client.
export function preview(now: number) {
  const samples: Sample[] = Array.from({ length: 61 }, (_, i) => {
    const peak = (offset: number) => Math.exp(-Math.pow((i - offset) / 1.7, 2));
    return {
      timestamp: new Date(now - (60 - i) * 5000).toISOString(),
      cpuPercent:
        i === 60
          ? 28
          : 21 +
            5 * Math.sin(i / 2) +
            4 * Math.sin(i * 1.65) +
            20 * peak(8) +
            30 * peak(21) +
            15 * peak(26) +
            45 * peak(39) +
            19 * peak(52),
      memoryPercent: i === 60 ? 62 : 57 + 2 * Math.sin(i / 3) + 0.7 * Math.sin(i) + (i > 35 ? 5 : 0),
    };
  });
  const containers: Container[] = [
    ['home-assistant', 'ghcr.io/home-assistant/home-assistant:stable', 8123, 4.2, 540],
    ['immich-server', 'ghcr.io/immich-app/immich-server:release', 2283, 10.5, 936],
    ['nginx-proxy', 'nginx:alpine', 80, 0.7, 38],
    ['postgres', 'postgres:17', 5432, 3.2, 301],
    ['redis', 'redis:alpine', 6379, 0.3, 42],
    ['jellyfin', 'jellyfin/jellyfin:latest', 8096, 0, 0],
  ].map(([name, image, port, cpu, memory], i) => ({
    id: 'sample-' + i,
    name: String(name),
    image: String(image),
    state: memory ? 'running' : 'exited',
    status: memory ? 'Up 3 days' : 'Exited (0)',
    cpuPercent: Number(cpu),
    memoryBytes: Number(memory) * MiB,
    ports: [{ hostPort: Number(port), containerPort: Number(port), protocol: 'tcp' }],
  }));
  const data: Snapshot = {
    collectedAt: new Date(now).toISOString(),
    system: {
      hostname: 'ubuntu-home',
      operatingSystem: 'Ubuntu 24.04 LTS',
      uptimeSeconds: 18 * 86400 + 6 * 3600,
      cpu: { usagePercent: 28, temperatureCelsius: 48, logicalCores: 8 },
      memory: { usedBytes: 19.84 * GiB, totalBytes: 32 * GiB, usagePercent: 62 },
      disks: [
        {
          device: 'nvme0n1p2',
          mountpoint: '/',
          usedBytes: 226 * GiB,
          totalBytes: 512 * GiB,
          usagePercent: 44,
        },
        {
          device: 'sda1',
          mountpoint: '/mnt/data',
          usedBytes: 1464 * GiB,
          totalBytes: 2048 * GiB,
          usagePercent: 71.5,
        },
      ],
      networks: [
        { name: 'enp3s0', isUp: true, receiveBytesPerSecond: 12.8 * MiB, sendBytesPerSecond: 2.4 * MiB },
      ],
    },
    docker: { available: true, controlEnabled: false, containers },
  };
  return { samples, data };
}
