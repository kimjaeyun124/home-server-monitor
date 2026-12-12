import { useEffect, useRef, useState } from 'react';
import {
  ActivityIndicator,
  Alert,
  Pressable,
  RefreshControl,
  ScrollView,
  StatusBar,
  Text,
  useWindowDimensions,
  useColorScheme,
  View,
} from 'react-native';
import { SafeAreaProvider, SafeAreaView, useSafeAreaInsets } from 'react-native-safe-area-context';
import {
  LayoutDashboard,
  Boxes,
  Check,
  HardDrive,
  Plus,
  RefreshCw,
  Server,
  Trash2,
  ChevronDown,
  Moon,
  Sun,
} from 'lucide-react-native';
import type { Profile } from './src/agent';
import { addProfile, loadProfiles, removeProfile, saveDirectory, type Library } from './src/profiles';
import { useMonitor } from './src/useMonitor';
import { Brand, Button, IconButton, Notice, Section, Night, useUI } from './src/ui';
import ServerForm from './src/ServerForm';
import DockerList from './src/DockerList';
import Overview from './src/Overview';

import { preview } from './src/demo';

const tabs = [
  { name: '개요', icon: LayoutDashboard },
  { name: 'Docker', icon: Boxes },
  { name: '서버', icon: Server },
] as const;
type Tab = (typeof tabs)[number]['name'];

type PageProps = {
  tab: Tab;
  select: (tab: Tab, containerId?: string) => void;
  initialContainer?: string;
  compact: boolean;
  split: boolean;
  add: () => void;
  theme: React.ReactNode;
};
function LivePage({ profile, ...props }: PageProps & { profile: Profile }) {
  const state = useMonitor(profile);
  return <Dashboard {...props} profile={profile} {...state} />;
}
function DemoPage(props: PageProps) {
  const [sample] = useState(() => preview(Date.now()));
  return <Dashboard {...props} {...sample} refreshing={false} error="" />;
}

function Dashboard({
  profile,
  tab,
  select,
  initialContainer,
  compact,
  split,
  add,
  theme,
  data,
  samples,
  error,
  refresh,
  refreshing,
}: PageProps & Omit<ReturnType<typeof useMonitor>, 'refresh'> & { profile?: Profile; refresh?: () => void }) {
  const { s, color } = useUI();
  const docker = tab === 'Docker';
  const host = profile?.name ?? data?.system.hostname;
  const header = (
    <>
      <View style={s.rowBetween}>
        <View style={{ flex: 1, gap: 5 }}>
          <Pressable
            accessibilityLabel={[docker && 'Docker', host, '서버 전환'].filter(Boolean).join(' ')}
            accessibilityRole="button"
            hitSlop={6}
            onPress={() => select('서버')}
            style={[s.row, { minHeight: 44 }]}
          >
            <Text style={s.title} numberOfLines={2}>
              {docker ? 'Docker' : host}
            </Text>
            <ChevronDown size={18} color={color.muted} />
          </Pressable>
          <View style={[s.row, { gap: 7, flexWrap: 'wrap' }]}>
            <View
              style={[
                s.chip,
                {
                  backgroundColor: !profile
                    ? color.tint
                    : error
                      ? color.warn
                      : data
                        ? color.mint
                        : color.track,
                },
              ]}
            >
              <Text
                style={[
                  s.small,
                  {
                    fontWeight: '600',
                    color: !profile ? color.blue : error ? color.amber : data ? color.green : color.muted,
                  },
                ]}
              >
                {!profile ? '데모' : error ? '연결 끊김' : data ? '연결됨' : '연결 중'}
              </Text>
            </View>
            <Text numberOfLines={1} style={[s.caption, { flexShrink: 1 }]}>
              {docker
                ? host
                : profile
                  ? data
                    ? (error ? '마지막 측정  ' : '') + new Date(data.collectedAt).toLocaleTimeString('ko-KR')
                    : ''
                  : data?.system.operatingSystem}
            </Text>
          </View>
        </View>
        <View style={[s.row, { gap: 3 }]}>
          {theme}
          {refresh ? (
            <IconButton label="새로고침" icon={RefreshCw} onPress={refresh} />
          ) : (
            <IconButton label="서버 추가" icon={Plus} onPress={add} />
          )}
        </View>
      </View>
      {!!error && <Notice text={error} />}
    </>
  );
  if (docker && data) {
    return (
      <DockerList
        header={header}
        initialContainer={initialContainer}
        compact={compact}
        data={data}
        profile={profile}
        online={!!profile && !error && !refreshing}
        refreshing={refreshing}
        refresh={refresh}
        split={split}
      />
    );
  }
  return (
    <ScrollView
      key={tab}
      contentContainerStyle={[s.body, split && { padding: 24, gap: 20 }]}
      keyboardShouldPersistTaps="handled"
      refreshControl={
        refresh ? (
          <RefreshControl refreshing={refreshing} onRefresh={refresh} tintColor={color.blue} />
        ) : undefined
      }
    >
      {header}
      {data ? (
        <Overview
          data={data}
          samples={samples}
          split={split}
          compact={compact}
          openDocker={(id) => select('Docker', id)}
        />
      ) : error && refresh ? (
        <Section title="서버에 연결할 수 없습니다">
          <Button secondary label="다시 연결" onPress={refresh} />
        </Section>
      ) : (
        <View
          accessible
          accessibilityLabel="서버 상태를 읽고 있습니다"
          accessibilityState={{ busy: true }}
          style={{ gap: 14 }}
        >
          {[0, 1, 2].map((i) => (
            <View key={i} style={s.card}>
              <View style={{ width: '35%', height: 14, borderRadius: 7, backgroundColor: color.line }} />
              <View
                style={{ height: !i && !docker ? 220 : 75, borderRadius: 12, backgroundColor: color.paper }}
              />
            </View>
          ))}
        </View>
      )}
    </ScrollView>
  );
}

function Console({ dark, toggle }: { dark: boolean; toggle: () => void }) {
  const { s, color } = useUI();
  const screen = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const width = screen.width - insets.left - insets.right;
  const height = screen.height - insets.top - insets.bottom;
  // 분할 화면과 가로 회전에서도 본문에 남는 폭으로 열 수를 결정합니다.
  const scale = Math.max(1, screen.fontScale);
  const wide = width >= 720 * scale && height >= 460 * scale;
  const railWidth = Math.round((width < 920 ? 178 : 202) * scale);
  const contentWidth = width - (wide ? railWidth : 0);
  const split = contentWidth >= 710 * scale;
  const compact = contentWidth < 520 * scale;
  const theme = (
    <IconButton label={dark ? '라이트 모드' : '다크 모드'} icon={dark ? Sun : Moon} onPress={toggle} />
  );
  const [library, setLibrary] = useState<Library | null>(null),
    [storageError, setStorageError] = useState('');
  const [tab, setTab] = useState<Tab>('개요'),
    [form, setForm] = useState(false);
  const [initialContainer, setInitialContainer] = useState<string>();
  function select(tab: Tab, containerId?: string) {
    setInitialContainer(containerId);
    setTab(tab);
  }
  const lock = useRef(false);
  const [busy, setBusy] = useState(false);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    loadProfiles()
      .then((next) => {
        if (active) {
          setLibrary(next);
          setStorageError('');
        }
      })
      .catch(() => {
        if (active)
          setStorageError('기기 보안 저장소를 열 수 없습니다. 기기 잠금을 해제한 뒤 다시 시도해 주세요.');
      });
    return () => {
      active = false;
    };
  }, [attempt]);
  const selected = library?.profiles.find((p) => p.id === library.active);
  async function change(save: () => Promise<Library>, nextTab?: Tab) {
    if (lock.current) return false;
    lock.current = true;
    setBusy(true);
    try {
      const next = await save();
      setLibrary(next);
      setStorageError('');
      if (nextTab) setTab(nextTab);
      return true;
    } catch {
      setStorageError('서버 설정을 저장할 수 없습니다. 기기 잠금과 저장 공간을 확인해 주세요.');
      return false;
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }
  function forget(p: Profile) {
    if (!library) return;
    Alert.alert('서버 등록 해제', p.name + '의 주소와 접근 토큰을 이 기기에서 삭제할까요?', [
      { text: '취소', style: 'cancel' },
      {
        text: '등록 해제',
        style: 'destructive',
        onPress: () => void change(() => removeProfile(library, p.id)),
      },
    ]);
  }

  function choose(p: Profile) {
    if (!library || busy) return;
    if (selected?.id === p.id) setTab('개요');
    else void change(() => saveDirectory({ ...library, active: p.id }), '개요');
  }
  const add = () => setForm(true);
  const nav = (
    <View accessibilityRole="tablist" style={wide ? { gap: 5 } : s.bottom}>
      {tabs.map((t) => {
        const active = tab === t.name;
        const ink = active ? color.blue : color.muted;
        return (
          <Pressable
            key={t.name}
            accessibilityRole="tab"
            accessibilityLabel={t.name}
            accessibilityState={{ selected: active }}
            onPress={() => select(t.name)}
            style={({ pressed }) => [
              wide ? s.railItem : s.tab,
              (pressed || active) && { backgroundColor: color.tint },
            ]}
          >
            <t.icon size={wide ? 19 : 22} color={ink} strokeWidth={active ? 2.35 : 1.8} />
            <Text style={[s.tabText, { color: ink, fontSize: wide ? 15 : 12 }]}>{t.name}</Text>
          </Pressable>
        );
      })}
    </View>
  );
  const rail = (
    <View style={[s.rail, { width: railWidth }, width < 920 && { paddingHorizontal: 10 }]}>
      <View style={{ paddingLeft: 6, marginBottom: 28 }}>
        <Brand />
      </View>
      {nav}
      <View style={[s.line, { marginVertical: 15 }]} />
      <Text style={[s.caption, { paddingHorizontal: 12 }]}>내 서버</Text>
      <ScrollView style={{ flex: 1 }}>
        {library?.profiles.map((p) => (
          <Pressable
            key={p.id}
            onPress={() => choose(p)}
            accessibilityRole="button"
            style={[s.railItem, selected?.id === p.id && { backgroundColor: color.paper }]}
            disabled={busy}
          >
            <Server size={17} color={color.muted} />
            <Text style={s.name} numberOfLines={1}>
              {p.name}
            </Text>
          </Pressable>
        ))}
        {!selected && (
          <Pressable
            accessibilityRole="button"
            accessibilityHint="데모 서버 열기"
            onPress={() => setTab('개요')}
            style={[s.railItem, { backgroundColor: color.paper }]}
          >
            <Server size={17} color={color.muted} />
            <View style={{ flex: 1, gap: 3 }}>
              <Text style={s.name} numberOfLines={1}>
                ubuntu-home
              </Text>
              <Text style={[s.small, { color: color.blue }]}>데모 서버</Text>
            </View>
          </Pressable>
        )}
      </ScrollView>
      {tab !== '서버' && <Button label="서버 추가" secondary icon={Plus} onPress={add} />}
    </View>
  );
  const servers = (
    <ScrollView contentContainerStyle={[s.body, { maxWidth: 760 }]}>
      <View style={s.rowBetween}>
        <Text style={s.title} accessibilityRole="header">
          서버 관리
        </Text>
        {theme}
      </View>
      {!!storageError && <Notice text={storageError} />}
      <Section title="내 서버" trailing={<Text style={s.caption}>{library?.profiles.length}대</Text>}>
        {!selected && (
          <View style={{ gap: 12 }}>
            <View style={[s.row, { paddingVertical: 6 }]}>
              <View style={s.iconTile}>
                <Server color={color.blue} size={20} />
              </View>
              <View style={{ flex: 1, gap: 4 }}>
                <Text style={s.name}>첫 서버 연결</Text>
                <Text style={s.muted}>
                  지금은 예시 데이터를 보고 있습니다. 서버를 추가하면 실시간 상태가 표시됩니다.
                </Text>
              </View>
            </View>
          </View>
        )}
        {library?.profiles.map((p) => (
          <View key={p.id} style={s.listRow}>
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={p.name + ' 선택'}
              disabled={busy}
              onPress={() => choose(p)}
              style={[s.row, { flex: 1, minHeight: 48 }]}
            >
              {!compact && (
                <View style={s.iconTile}>
                  <HardDrive size={19} color={color.blue} />
                </View>
              )}
              <View style={{ flex: 1, gap: 3 }}>
                <Text style={s.name}>{p.name}</Text>
                <Text style={s.small} numberOfLines={2}>
                  {p.address}
                </Text>
              </View>
              {p.id === selected?.id && <Check size={18} color={color.blue} />}
            </Pressable>
            <IconButton label={p.name + ' 등록 해제'} icon={Trash2} onPress={() => forget(p)} />
          </View>
        ))}
        <Button label="서버 추가" onPress={add} disabled={busy} icon={Plus} />
      </Section>
    </ScrollView>
  );
  const page = { tab, select, initialContainer, add, theme, compact, split };
  return (
    <SafeAreaView style={[s.page, { backgroundColor: color.card }]} edges={['bottom', 'left', 'right']}>
      <SafeAreaView style={s.page} edges={['top']}>
        <StatusBar barStyle={dark ? 'light-content' : 'dark-content'} />
        {!library ? (
          <View style={s.body}>
            {storageError ? (
              <>
                <Notice text={storageError} />
                <Button label="다시 시도" onPress={() => setAttempt((a) => a + 1)} />
              </>
            ) : (
              <ActivityIndicator color={color.blue} />
            )}
          </View>
        ) : (
          <View style={{ flex: 1, flexDirection: wide ? 'row' : 'column' }}>
            {wide && rail}
            <View style={{ flex: 1 }}>
              {tab === '서버' ? (
                servers
              ) : selected ? (
                <LivePage key={selected.id} {...page} profile={selected} />
              ) : (
                <DemoPage {...page} />
              )}
            </View>
            {!wide && nav}
          </View>
        )}
      </SafeAreaView>
      {form && library && (
        <ServerForm
          existing={library.profiles}
          close={() => setForm(false)}
          save={async (p) => {
            if (!(await change(() => addProfile(library, p), '개요')))
              throw new Error('기기 보안 저장소에 서버를 저장하지 못했습니다.');
            setForm(false);
          }}
        />
      )}
    </SafeAreaView>
  );
}
export default function App() {
  const system = useColorScheme();
  const [override, setOverride] = useState<boolean>();
  const dark = override ?? system === 'dark';
  return (
    <SafeAreaProvider>
      <Night.Provider value={dark}>
        <Console dark={dark} toggle={() => setOverride(!dark)} />
      </Night.Provider>
    </SafeAreaProvider>
  );
}
