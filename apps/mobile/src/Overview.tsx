import { Pressable, Text, View } from 'react-native';
import {
  ArrowDownLeft,
  ArrowUpRight,
  ChevronRight,
  CircleCheck,
  CirclePause,
  HardDrive,
  Network,
} from 'lucide-react-native';
import type { Snapshot, Sample } from './agent';
import { Section, Meter, bytes, pct, ContainerSummary, useUI } from './ui';
import Trend from './Trend';

export default function Overview({
  data,
  samples,
  split,
  compact,
  openDocker,
}: {
  data: Snapshot;
  samples: Sample[];
  split: boolean;
  compact: boolean;
  openDocker: (containerId?: string) => void;
}) {
  const { s, color } = useUI();
  const { system, docker } = data;
  const disks = system.disks ?? [];
  const interfaces = (system.networks ?? []).filter((n) => n.isUp);
  const containers = docker.containers ?? [];
  const running = containers.reduce((count, c) => count + Number(c.state === 'running'), 0);
  const seconds = system.uptimeSeconds;
  const uptime =
    seconds == null
      ? '—'
      : Math.floor(seconds / 86400) +
        '일 ' +
        Math.floor((seconds % 86400) / 3600) +
        '시간 ' +
        Math.floor((seconds % 3600) / 60) +
        '분';
  const storage = (
    <Section title="스토리지" trailing={<HardDrive size={18} color={color.muted} />}>
      {disks.length ? (
        disks.map((d) => (
          <View key={d.device + '|' + d.mountpoint} style={{ gap: 7 }}>
            <View style={s.rowBetween}>
              <Text style={s.name}>{d.mountpoint === '/' ? '시스템  /' : d.mountpoint}</Text>
              <Text
                style={[s.digits, d.usagePercent != null && d.usagePercent >= 85 && { color: color.amber }]}
              >
                {pct(d.usagePercent)}
              </Text>
            </View>
            <Meter
              value={d.usagePercent}
              tint={d.usagePercent != null && d.usagePercent >= 85 ? color.amber : color.blue}
            />
            <Text style={s.small}>
              {bytes(d.usedBytes)} / {bytes(d.totalBytes)}
            </Text>
          </View>
        ))
      ) : (
        <Text style={s.muted}>수집된 볼륨이 없습니다.</Text>
      )}
    </Section>
  );
  const traffic = (
    <Section title="네트워크" trailing={<Network size={18} color={color.muted} />}>
      {interfaces.length ? (
        interfaces.map((n) => (
          <View key={n.name} style={{ gap: 10 }}>
            <Text style={s.caption}>{n.name}</Text>
            <View style={[s.rowBetween, { flexWrap: 'wrap' }]}>
              {[
                { label: '수신', icon: ArrowDownLeft, value: n.receiveBytesPerSecond, ink: color.blue },
                { label: '송신', icon: ArrowUpRight, value: n.sendBytesPerSecond, ink: color.green },
              ].map((m) => (
                <View key={m.label} style={{ gap: 4 }}>
                  <View style={[s.row, { gap: 4 }]}>
                    <m.icon size={16} color={m.ink} />
                    <Text style={s.small}>{m.label}</Text>
                  </View>
                  <Text style={[s.digits, { fontSize: 16 }]}>
                    {m.value == null ? '—' : bytes(m.value) + '/s'}
                  </Text>
                </View>
              ))}
            </View>
          </View>
        ))
      ) : (
        <Text style={s.muted}>활성 인터페이스가 없습니다.</Text>
      )}
    </Section>
  );
  const summary = (
    <Section
      title="Docker"
      trailing={
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="컨테이너 전체 보기"
          hitSlop={12}
          style={[s.row, { gap: 3 }]}
          onPress={() => openDocker()}
        >
          <Text style={s.link}>전체 보기</Text>
          <ChevronRight size={16} color={color.blue} />
        </Pressable>
      }
    >
      {!docker.available ? (
        <Text style={s.muted}>Docker 상태를 확인할 수 없습니다.</Text>
      ) : (
        <>
          <View style={[s.row, { flexWrap: 'wrap', gap: 8 }]}>
            <View style={[s.row, s.chip, { gap: 5, backgroundColor: color.mint }]}>
              <CircleCheck size={16} color={color.green} />
              <Text style={[s.caption, { color: color.green }]}>실행 중 {running}</Text>
            </View>
            <View style={[s.row, s.chip, { gap: 5, backgroundColor: color.paper }]}>
              <CirclePause size={16} color={color.muted} />
              <Text style={s.caption}>미실행 {containers.length - running}</Text>
            </View>
          </View>
          <View>
            {containers.slice(0, 3).map((item) => (
              <Pressable
                key={item.id}
                accessibilityRole="button"
                accessibilityLabel={item.name + ' 상세 열기'}
                onPress={() => openDocker(item.id)}
                style={({ pressed }) => [s.listRow, pressed && { backgroundColor: color.tint }]}
              >
                <ContainerSummary
                  name={item.name}
                  state={item.state}
                  health={item.health}
                  cpuPercent={item.cpuPercent}
                  memoryBytes={item.memoryBytes}
                  cores={system.cpu.logicalCores}
                  compact={compact || split}
                />
              </Pressable>
            ))}
          </View>
        </>
      )}
    </Section>
  );
  const host = (
    <Section title="서버 정보">
      {[
        ['호스트', system.hostname],
        ['운영체제', system.operatingSystem],
        ['가동 시간', uptime],
      ].map(([key, value]) => (
        <View key={key} style={s.rowBetween}>
          <Text style={s.caption}>{key}</Text>
          <Text style={[s.name, { textAlign: 'right' }]}>{value || '—'}</Text>
        </View>
      ))}
    </Section>
  );
  const chart = <Trend data={data} samples={samples} roomy={split} />;
  return split ? (
    <View style={{ flexDirection: 'row', gap: 16 }}>
      <View style={{ flex: 1.5, gap: 16 }}>
        {chart}
        {summary}
      </View>
      <View style={{ flex: 1, gap: 16 }}>
        {storage}
        {traffic}
        {host}
      </View>
    </View>
  ) : (
    <>
      {chart}
      {summary}
      {storage}
      {traffic}
      {host}
    </>
  );
}
