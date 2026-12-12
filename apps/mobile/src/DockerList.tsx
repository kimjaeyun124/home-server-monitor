import { type ReactElement, useEffect, useMemo, useRef, useState } from 'react';
import { Alert, AppState, FlatList, Pressable, Text, TextInput, View } from 'react-native';
import { Box, ChevronDown, ChevronRight, Play, RotateCw, Square, Search, X } from 'lucide-react-native';
import { control, type ContainerAction, type Profile, type Snapshot } from './agent';
import { Button, Notice, bytes, containerCPU, useUI, IconButton } from './ui';

const verbs = { start: '시작', stop: '중지', restart: '재시작' };
export default function DockerList({
  header,
  split,
  refreshing,
  profile,
  data,
  online,
  refresh,
}: {
  header: ReactElement;
  split: boolean;
  refreshing: boolean;
  profile?: Profile;
  data: Snapshot;
  online: boolean;
  refresh?: () => void;
}) {
  const { s, color } = useUI();
  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState('전체');
  const [selected, setSelected] = useState<string | null>(null);
  const [working, setWorking] = useState<string | null>(null);
  const [message, setMessage] = useState('');
  const [failure, setFailure] = useState('');
  const pending = useRef(false);
  const mounted = useRef(false);
  const current = useRef({ data, online });
  current.current = { data, online };
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const items = data.docker.containers ?? [];
  const canControl = online && data.docker.available && data.docker.controlEnabled === true;
  function confirm(id: string, action: ContainerAction) {
    const item = items.find((c) => c.id === id);
    if (!profile || !refresh || !item || pending.current || !canControl) return;
    Alert.alert(
      '컨테이너 ' + verbs[action],
      profile.name + '의 ' + item.name + ' 컨테이너를 ' + verbs[action] + '할까요?',
      [
        { text: '취소', style: 'cancel' },
        {
          text: verbs[action],
          style: action === 'stop' ? 'destructive' : 'default',
          onPress: async () => {
            if (!mounted.current || pending.current || AppState.currentState !== 'active') return;
            const latest = current.current;
            const fresh = latest.data.docker.containers?.find((c) => c.id === id);
            if (
              !latest.online ||
              !latest.data.docker.controlEnabled ||
              !latest.data.docker.available ||
              !fresh ||
              fresh.state !== item.state ||
              Date.now() - Date.parse(latest.data.collectedAt) > 30000
            ) {
              setFailure('서버 또는 컨테이너 상태가 변경됐습니다. 상태를 다시 확인해 주세요.');
              refresh();
              return;
            }
            pending.current = true;
            setWorking(id);
            setFailure('');
            setMessage('');
            try {
              await control(profile, id, action);
              if (mounted.current) setMessage(item.name + ' ' + verbs[action] + ' 요청을 완료했습니다.');
            } catch (e) {
              if (mounted.current) setFailure(e instanceof Error ? e.message : '작업에 실패했습니다.');
            } finally {
              pending.current = false;
              if (mounted.current) {
                setWorking(null);
                refresh();
              }
            }
          },
        },
      ],
    );
  }

  const needle = query.trim().toLowerCase();
  const { filtered, runningCount } = useMemo(() => {
    let runningCount = 0;
    const filtered = items.filter((item) => {
      const running = item.state === 'running';
      if (running) runningCount += 1;
      if (filter !== '전체' && (filter === '실행 중') !== running) return false;
      return !needle || item.name.toLowerCase().includes(needle) || item.image.toLowerCase().includes(needle);
    });
    return { filtered, runningCount };
  }, [items, needle, filter]);
  return (
    <FlatList
      data={data.docker.available ? filtered : []}
      keyExtractor={(item) => item.id}
      initialNumToRender={10}
      maxToRenderPerBatch={8}
      windowSize={5}
      keyboardShouldPersistTaps="handled"
      keyboardDismissMode="on-drag"
      contentContainerStyle={[s.body, split && { padding: 24 }, { gap: 0 }]}
      refreshing={refreshing}
      onRefresh={refresh}
      ListHeaderComponent={
        <View style={{ gap: 14, paddingBottom: 12 }}>
          {header}
          {!!items.length && data.docker.available && (
            <>
              <View style={[s.row, s.field, { paddingVertical: 0, paddingRight: 3 }]}>
                <Search size={18} color={color.muted} />
                <TextInput
                  value={query}
                  onChangeText={setQuery}
                  placeholder="컨테이너 또는 이미지 검색"
                  accessibilityLabel="컨테이너 검색"
                  placeholderTextColor={color.muted}
                  autoCapitalize="none"
                  autoCorrect={false}
                  style={{ flex: 1, fontSize: 15, color: color.text, minHeight: 46 }}
                />
                {!!query && <IconButton label="검색어 지우기" icon={X} onPress={() => setQuery('')} />}
              </View>
              <View style={[s.row, { flexWrap: 'wrap', gap: 6 }]}>
                {['전체', '실행 중', '미실행'].map((title, i) => (
                  <Pressable
                    key={title}
                    accessibilityRole="button"
                    accessibilityState={{ selected: filter === title }}
                    onPress={() => setFilter(title)}
                    style={[
                      s.chip,
                      {
                        paddingHorizontal: 12,
                        justifyContent: 'center',
                        minHeight: 44,
                        borderRadius: 12,
                        backgroundColor: filter === title ? color.primary : color.card,
                      },
                    ]}
                  >
                    <Text style={[s.caption, { color: filter === title ? 'white' : color.muted }]}>
                      {title} {[items.length, runningCount, items.length - runningCount][i]}
                    </Text>
                  </Pressable>
                ))}
              </View>
            </>
          )}
          <View style={s.rowBetween}>
            <Text accessibilityRole="header" style={s.sectionTitle}>
              컨테이너
            </Text>
            <Text style={s.caption}>{data.docker.available ? filtered.length + '개' : '연결 불가'}</Text>
          </View>
          {!!message && (
            <Text accessibilityLiveRegion="polite" style={s.muted}>
              {message}
            </Text>
          )}
          {!!failure && <Notice text={failure} />}
        </View>
      }
      ListEmptyComponent={
        <View style={s.card}>
          <Text style={s.muted}>
            {!data.docker.available
              ? '에이전트가 Docker 엔진에 연결할 수 없습니다.'
              : !items.length
                ? '등록된 컨테이너가 없습니다.'
                : '조건에 맞는 컨테이너가 없습니다.'}
          </Text>
        </View>
      }
      renderItem={({ item, index }) => {
        const open = selected === item.id;
        const running = item.state === 'running';
        const actions: ContainerAction[] = running
          ? ['stop', 'restart']
          : ['exited', 'created'].includes(item.state)
            ? ['start']
            : [];
        return (
          <View
            style={{
              backgroundColor: color.card,
              paddingHorizontal: 16,
              borderTopLeftRadius: index === 0 ? 16 : 0,
              borderTopRightRadius: index === 0 ? 16 : 0,
              borderBottomLeftRadius: index === filtered.length - 1 ? 16 : 0,
              borderBottomRightRadius: index === filtered.length - 1 ? 16 : 0,
              paddingBottom: open ? 14 : 0,
            }}
          >
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={item.name + ' 상세'}
              accessibilityState={{ expanded: open }}
              onPress={() => setSelected(open ? null : item.id)}
              style={[s.listRow, { minHeight: 68 }, index === 0 && { borderTopWidth: 0 }]}
            >
              <View style={s.iconTile}>
                <Box color={color.blue} size={18} />
              </View>
              <View style={{ flex: 1, gap: 3 }}>
                <Text style={s.name} numberOfLines={open ? undefined : 1}>
                  {item.name}
                </Text>
                <Text style={[s.small, { color: running ? color.green : color.muted }]}>
                  {running ? '실행 중' : item.state === 'exited' ? '중지됨' : item.state}
                </Text>
              </View>
              {!open && running && (
                <Text style={s.digits}>
                  {containerCPU(item.cpuPercent, data.system.cpu.logicalCores)} CPU
                </Text>
              )}
              {open ? (
                <ChevronDown size={17} color={color.muted} />
              ) : (
                <ChevronRight size={17} color={color.muted} />
              )}
            </Pressable>
            {open && (
              <View
                style={{
                  gap: 10,
                  padding: 14,
                  marginTop: 10,
                  backgroundColor: color.paper,
                  borderRadius: 12,
                }}
              >
                <Text selectable style={s.muted}>
                  {item.image}
                </Text>
                <Text style={s.small}>
                  CPU {containerCPU(item.cpuPercent, data.system.cpu.logicalCores)} · 메모리{' '}
                  {bytes(item.memoryBytes)}
                </Text>
                {!!item.ports?.length && (
                  <Text style={s.small}>
                    포트{' '}
                    {item.ports
                      .map((p) => (p.hostPort ? p.hostPort + ' → ' : '') + p.containerPort + '/' + p.protocol)
                      .join(' · ')}
                  </Text>
                )}
                {canControl ? (
                  <View style={[s.row, { flexWrap: 'wrap' }]}>
                    {actions.map((a) => (
                      <Button
                        key={a}
                        secondary
                        label={verbs[a]}
                        icon={a === 'start' ? Play : a === 'restart' ? RotateCw : Square}
                        disabled={working !== null}
                        onPress={() => confirm(item.id, a)}
                      />
                    ))}
                  </View>
                ) : (
                  <Text style={s.small}>
                    {!profile ? '데모 · 읽기 전용' : online ? '읽기 전용' : '연결을 기다리는 중'}
                  </Text>
                )}
                {working === item.id && <Text style={s.small}>작업 처리 중…</Text>}
              </View>
            )}
          </View>
        );
      }}
    />
  );
}
