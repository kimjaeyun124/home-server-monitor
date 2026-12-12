import { useMemo, useState } from 'react';
import { Pressable, Text, View, useWindowDimensions } from 'react-native';
import { Cpu, MemoryStick, PinOff, Clock } from 'lucide-react-native';
import Svg, { Circle, Defs, LinearGradient, Line, Path, Stop } from 'react-native-svg';
import type { Sample, Snapshot } from './agent';
import { bytes, useUI, pct } from './ui';

const duration = 300000;
function clock(t: number, seconds = false) {
  const date = new Date(t);
  return [date.getHours(), date.getMinutes(), ...(seconds ? [date.getSeconds()] : [])]
    .map((n) => String(n).padStart(2, '0'))
    .join(':');
}

export default function Trend({
  samples,
  data,
  roomy,
}: {
  samples: Sample[];
  data: Snapshot;
  roomy: boolean;
}) {
  const { s, color } = useUI();
  const [width, setWidth] = useState(0);
  const { fontScale } = useWindowDimensions();
  const narrow = width > 0 && width < 228 * Math.max(1, fontScale);
  const [pin, setPin] = useState<string | null>(null);
  const end = Date.parse(data.collectedAt);
  const from = end - duration;
  const h = roomy ? 182 : 126;
  const y = (n: number) => 4 + ((100 - Math.max(0, Math.min(n, 100))) / 100) * (h - 8);
  // 선택점을 움직일 때는 시각 파싱과 두 SVG 경로 생성을 반복하지 않습니다.
  const { points, paths } = useMemo(() => {
    const points: (Sample & { x: number })[] = [];
    for (const sample of samples) {
      const t = Date.parse(sample.timestamp);
      if (t >= from && t <= end) points.push({ ...sample, x: 4 + ((t - from) / duration) * (width - 8) });
    }
    function pathFor(key: 'cpuPercent' | 'memoryPercent') {
      let line = '',
        area = '',
        first: number | undefined,
        last = 0;
      function close() {
        if (first != null) area += ' L' + last + ' ' + h + ' H' + first + ' Z ';
        first = undefined;
      }
      for (const p of points) {
        const value = p[key];
        if (value == null) {
          close();
          continue;
        }
        const px = p.x;
        const part = (first == null ? 'M' : 'L') + px.toFixed(1) + ' ' + y(value).toFixed(1) + ' ';
        line += part;
        area += part;
        first ??= px;
        last = px;
      }
      close();
      return { line, area };
    }
    return { points, paths: { cpuPercent: pathFor('cpuPercent'), memoryPercent: pathFor('memoryPercent') } };
  }, [samples, from, end, width, h]);
  const selected = pin == null ? undefined : points.find((p) => p.timestamp === pin);
  function series(key: 'cpuPercent' | 'memoryPercent', ink: string, fill: string) {
    const { line, area } = paths[key];
    const marker = selected ?? points[points.length - 1];
    return line ? (
      <>
        <Path d={area} fill={'url(#' + fill + ')'} />
        <Path
          d={line}
          stroke={ink}
          fill="none"
          strokeWidth={2.25}
          strokeLinejoin="round"
          strokeLinecap="round"
        />
        {marker[key] != null && (
          <Circle
            cx={marker.x}
            cy={y(marker[key])}
            r={selected ? 5 : 4}
            fill={ink}
            strokeWidth={1.6}
            stroke={color.card}
          />
        )}
      </>
    ) : null;
  }
  const cpu = data.system.cpu;
  const ram = data.system.memory;
  const currentCPU = selected ? selected.cpuPercent : cpu.usagePercent;
  const currentRAM = selected ? selected.memoryPercent : ram.usagePercent;
  const used = selected
    ? currentRAM != null && ram.totalBytes != null
      ? (ram.totalBytes * currentRAM) / 100
      : null
    : ram.usedBytes;
  const note = [
    cpu.logicalCores != null ? cpu.logicalCores + '코어' : '',
    !selected && cpu.temperatureCelsius != null ? Math.round(cpu.temperatureCelsius) + '°C' : '',
  ]
    .filter(Boolean)
    .join('  ·  ');
  return (
    <View style={[s.card, { gap: 16, flexGrow: 1, justifyContent: 'space-between' }]}>
      <View style={[s.rowBetween, { minHeight: 44, flexWrap: 'wrap' }]}>
        <Text accessibilityRole="header" style={s.sectionTitle}>
          리소스 사용량
        </Text>
        {selected ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={`${clock(Date.parse(selected.timestamp), true)} 고정 해제`}
            style={[s.row, { minHeight: 44 }]}
            onPress={() => setPin(null)}
          >
            <Text style={s.link}>{clock(Date.parse(selected.timestamp), true)}</Text>
            <PinOff size={16} color={color.blue} />
          </Pressable>
        ) : (
          <View style={[s.row, { gap: 5 }]}>
            <Clock color={color.muted} size={14} />
            <Text style={s.small}>최근 5분</Text>
          </View>
        )}
      </View>
      <View style={[s.row, narrow && { flexDirection: 'column', alignItems: 'stretch', gap: 14 }]}>
        {[
          { label: 'CPU', icon: Cpu, ink: color.blue, value: currentCPU, note: note || '정보 없음' },
          {
            label: '메모리',
            icon: MemoryStick,
            ink: color.purple,
            value: currentRAM,
            note: bytes(used) + ' / ' + bytes(ram.totalBytes),
          },
        ].map((m, i) => (
          <View
            key={m.label}
            style={{
              flex: narrow ? undefined : 1,
              gap: 5,
              borderLeftWidth: i && !narrow ? 1 : 0,
              borderColor: color.line,
              paddingLeft: i && !narrow ? 16 : 0,
            }}
          >
            <View style={[s.row, { gap: 6 }]}>
              <View
                style={[
                  s.tile,
                  { width: 26, height: 26, borderRadius: 8, backgroundColor: i ? color.lilac : color.tint },
                ]}
              >
                <m.icon size={16} color={m.ink} />
              </View>
              <Text style={[s.caption, { color: m.ink }]}>{m.label}</Text>
            </View>
            <Text style={s.value}>{pct(m.value)}</Text>
            <Text style={s.small}>{m.note}</Text>
          </View>
        ))}
      </View>
      {points.length < 2 ? (
        <View style={{ minHeight: h, justifyContent: 'center' }}>
          <Text style={s.muted}>측정 기록을 모으고 있습니다.</Text>
        </View>
      ) : (
        <View style={{ flexDirection: 'row', gap: 6 }}>
          <View
            style={{ height: h + 8, marginTop: -4, justifyContent: 'space-between', alignItems: 'flex-end' }}
          >
            {[100, 75, 50, 25, 0].map((v) => (
              <Text key={v} style={[s.small, { fontSize: 11, lineHeight: 15 }]}>
                {v}%
              </Text>
            ))}
          </View>
          <View style={{ flex: 1, gap: 6 }} onLayout={(e) => setWidth(e.nativeEvent.layout.width)}>
            <Pressable
              accessibilityRole="button"
              accessibilityLabel="측정 시점 고정 또는 해제"
              style={{ height: h }}
              onPress={(e) => {
                const px = e.nativeEvent.locationX;
                const closest = points.reduce((a, b) => (Math.abs(a.x - px) < Math.abs(b.x - px) ? a : b));
                setPin(closest === selected ? null : closest.timestamp);
              }}
            >
              {width > 8 && (
                <View pointerEvents="none">
                  <Svg width={width} height={h}>
                    <Defs>
                      {[color.blue, color.purple].map((ink, i) => (
                        <LinearGradient key={ink} id={i ? 'ram' : 'cpu'} x1="0" y1="0" x2="0" y2="1">
                          <Stop offset="0" stopColor={ink} stopOpacity={i ? 0.1 : 0.24} />
                          <Stop offset="1" stopColor={ink} stopOpacity={0.01} />
                        </LinearGradient>
                      ))}
                    </Defs>
                    {[0, 25, 50, 75, 100].map((n) => (
                      <Line
                        key={n}
                        x1={4}
                        x2={width - 4}
                        y1={y(n)}
                        y2={y(n)}
                        stroke={color.line}
                        strokeDasharray="3 4"
                      />
                    ))}
                    {selected && (
                      <Line
                        x1={selected.x}
                        x2={selected.x}
                        y1={0}
                        y2={h}
                        stroke={color.muted}
                        strokeDasharray="4 3"
                      />
                    )}
                    {series('memoryPercent', color.purple, 'ram')}
                    {series('cpuPercent', color.blue, 'cpu')}
                  </Svg>
                </View>
              )}
            </Pressable>
            <View style={s.rowBetween}>
              {(narrow ? [from, end] : [from, from + duration / 2, end]).map((t) => (
                <Text key={t} style={[s.small, { fontSize: 11 }]}>
                  {clock(t, !narrow)}
                </Text>
              ))}
            </View>
          </View>
        </View>
      )}
    </View>
  );
}
