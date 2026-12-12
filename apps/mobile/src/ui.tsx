import { createContext, useContext, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, StyleSheet, Text, View } from 'react-native';
import { Activity, type LucideIcon } from 'lucide-react-native';

const light = {
  paper: '#f4f6fa',
  card: '#ffffff',
  text: '#111d32',
  muted: '#596981',
  line: '#e1e7f0',
  blue: '#205de5',
  tint: '#eaf1ff',
  purple: '#8954d6',
  lilac: '#f3edff',
  green: '#08775f',
  mint: '#e5f8ef',
  red: '#bf3434',
  amber: '#a34b0d',
  warn: '#fff1df',
  error: '#fff0ed',
  track: '#e9edf5',
  primary: '#225cde',
};
const dark = {
  paper: '#0e141f',
  card: '#181f2d',
  text: '#f4f7ff',
  muted: '#abb9ce',
  line: '#2d394b',
  blue: '#80acff',
  tint: '#20365b',
  purple: '#b692ff',
  lilac: '#332954',
  green: '#61dab8',
  mint: '#123b35',
  red: '#ff9a93',
  amber: '#ffc17c',
  warn: '#473321',
  error: '#44272a',
  track: '#303c51',
  primary: '#285fdc',
};
export const Night = createContext(false);
export function useUI() {
  return useContext(Night) ? night : day;
}
export function Brand() {
  const { s } = useUI();
  return (
    <View style={s.brand}>
      <View style={s.brandMark}>
        <Activity size={22} color="white" strokeWidth={2.3} />
      </View>
      <Text style={s.brandName}>Home Server</Text>
    </View>
  );
}
export function Button({
  label,
  onPress,
  secondary,
  busy,
  disabled,
  icon: Icon,
}: {
  label: string;
  onPress: () => void;
  secondary?: boolean;
  busy?: boolean;
  disabled?: boolean;
  icon?: LucideIcon;
}) {
  const { color, s } = useUI();
  const ink = secondary ? color.blue : '#fff';
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled: !!disabled || !!busy, busy: !!busy }}
      disabled={disabled || busy}
      onPress={onPress}
      style={({ pressed }) => [
        s.button,
        secondary && s.secondary,
        (pressed || disabled || busy) && { opacity: 0.62 },
      ]}
    >
      {busy ? <ActivityIndicator color={ink} size="small" /> : Icon && <Icon size={17} color={ink} />}
      <Text style={[s.buttonText, { color: ink }]}>{label}</Text>
    </Pressable>
  );
}
export function IconButton({
  label,
  icon: Icon,
  onPress,
}: {
  label: string;
  icon: LucideIcon;
  onPress: () => void;
}) {
  const { color, s } = useUI();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={onPress}
      style={({ pressed }) => [s.iconButton, pressed && { backgroundColor: color.tint }]}
    >
      <Icon color={color.muted} size={20} />
    </Pressable>
  );
}
export function Section({
  title,
  trailing,
  children,
}: {
  title: string;
  trailing?: ReactNode;
  children: ReactNode;
}) {
  const { s } = useUI();
  return (
    <View style={s.card}>
      <View style={s.rowBetween}>
        <Text accessibilityRole="header" style={s.sectionTitle}>
          {title}
        </Text>
        {trailing}
      </View>
      {children}
    </View>
  );
}
export function Notice({ text }: { text: string }) {
  const { s } = useUI();
  return (
    <Text accessibilityRole="alert" style={s.notice}>
      {text}
    </Text>
  );
}
export function Meter({ value, tint }: { value?: number | null; tint?: string }) {
  const { color, s } = useUI();
  return (
    <View style={s.track}>
      <View
        style={{
          height: 6,
          borderRadius: 4,
          backgroundColor: tint ?? color.blue,
          width: `${Math.min(100, Math.max(0, value ?? 0))}%`,
        }}
      />
    </View>
  );
}
export function pct(n?: number | null) {
  return n == null ? '—' : Math.round(n) + '%';
}
// Docker의 원본 값은 코어별 사용률의 합입니다. Mac과 같은 호스트 기준으로 표시합니다.
export function containerCPU(value: number | null | undefined, cores: number | null | undefined) {
  if (value == null || !Number.isFinite(value)) return '—';
  return (cores && cores > 0 ? value / cores : value).toFixed(1) + '%';
}
export function bytes(n?: number | null) {
  if (n == null) return '—';
  if (n < 1024) return Math.round(n) + ' B';
  const i = Math.min(4, Math.floor(Math.log(n) / Math.log(1024)));
  return Number((n / 1024 ** i).toFixed(1)) + ' ' + ['B', 'KiB', 'MiB', 'GiB', 'TiB'][i];
}
function styles(color: typeof light) {
  return StyleSheet.create({
    page: { flex: 1, backgroundColor: color.paper },
    body: {
      paddingHorizontal: 16,
      paddingVertical: 16,
      gap: 14,
      maxWidth: 1220,
      width: '100%',
      alignSelf: 'center',
    },
    toolbar: {
      paddingHorizontal: 18,
      minHeight: 56,
      backgroundColor: color.card,
      borderBottomWidth: 1,
      borderColor: color.line,
      flexDirection: 'row',
      alignItems: 'center',
      justifyContent: 'space-between',
    },
    brand: { flexDirection: 'row', alignItems: 'center', gap: 9 },
    brandMark: {
      width: 32,
      height: 32,
      borderRadius: 10,
      backgroundColor: color.primary,
      alignItems: 'center',
      justifyContent: 'center',
    },
    brandName: { flexShrink: 1, fontSize: 17, fontWeight: '700', color: color.text },
    title: { fontSize: 27, letterSpacing: -0.2, fontWeight: '700', flexShrink: 1, color: color.text },
    sectionTitle: { fontSize: 17, fontWeight: '700', color: color.text, flexShrink: 1 },
    name: { fontSize: 15, fontWeight: '600', color: color.text, flexShrink: 1 },
    muted: { fontSize: 14, lineHeight: 21, color: color.muted },
    small: { fontSize: 12, lineHeight: 18, color: color.muted },
    value: {
      fontSize: 30,
      letterSpacing: -0.35,
      fontVariant: ['tabular-nums'],
      fontWeight: '600',
      color: color.text,
    },
    card: {
      padding: 18,
      gap: 14,
      backgroundColor: color.card,
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: color.line,
      borderRadius: 16,
      minWidth: 0,
    },
    row: { flexDirection: 'row', gap: 9, alignItems: 'center' },
    rowBetween: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 10 },
    listRow: {
      minHeight: 56,
      paddingVertical: 10,
      gap: 9,
      borderTopWidth: StyleSheet.hairlineWidth,
      borderColor: color.line,
      flexDirection: 'row',
      alignItems: 'center',
    },
    iconTile: {
      width: 38,
      height: 38,
      borderRadius: 10,
      backgroundColor: color.tint,
      justifyContent: 'center',
      alignItems: 'center',
    },
    button: {
      backgroundColor: color.primary,
      paddingHorizontal: 15,
      minHeight: 48,
      paddingVertical: 8,
      borderRadius: 10,
      flexDirection: 'row',
      alignItems: 'center',
      justifyContent: 'center',
      gap: 8,
    },
    buttonText: { flexShrink: 1, textAlign: 'center', fontSize: 15, fontWeight: '600' },
    secondary: { backgroundColor: color.tint },
    iconButton: { height: 44, width: 44, alignItems: 'center', justifyContent: 'center', borderRadius: 10 },
    track: { height: 6, overflow: 'hidden', borderRadius: 4, backgroundColor: color.track },
    notice: {
      color: color.red,
      fontSize: 14,
      lineHeight: 21,
      backgroundColor: color.error,
      padding: 12,
      borderRadius: 10,
    },
    field: {
      borderWidth: 1,
      borderColor: color.line,
      backgroundColor: color.card,
      color: color.text,
      minHeight: 49,
      paddingHorizontal: 13,
      paddingVertical: 10,
      fontSize: 16,
      borderRadius: 10,
    },
    tab: {
      flex: 1,
      justifyContent: 'center',
      alignItems: 'center',
      gap: 3,
      padding: 7,
      minHeight: 54,
      borderRadius: 10,
    },
    tabText: { flexShrink: 1, textAlign: 'center', color: color.muted, fontSize: 12, fontWeight: '600' },
    bottom: {
      flexDirection: 'row',
      backgroundColor: color.card,
      borderTopWidth: StyleSheet.hairlineWidth,
      borderColor: color.line,
      paddingHorizontal: 8,
      paddingVertical: 4,
    },
    rail: {
      backgroundColor: color.card,
      borderRightWidth: 1,
      borderColor: color.line,
      padding: 14,
      paddingTop: 22,
      gap: 5,
    },
    railItem: {
      flexDirection: 'row',
      alignItems: 'center',
      padding: 12,
      borderRadius: 10,
      minHeight: 47,
      gap: 10,
    },

    chip: { borderRadius: 8, paddingHorizontal: 8, paddingVertical: 4, backgroundColor: color.tint },
    caption: { fontWeight: '600', color: color.muted, fontSize: 13, lineHeight: 19 },
    fieldGroup: { gap: 8 },
    tile: {
      width: 32,
      height: 32,
      borderRadius: 10,
      backgroundColor: color.tint,
      alignItems: 'center',
      justifyContent: 'center',
    },
    digits: { fontVariant: ['tabular-nums'], fontSize: 14, fontWeight: '600', color: color.text },
    link: { color: color.blue, fontSize: 14, fontWeight: '600' },
    line: { height: StyleSheet.hairlineWidth, backgroundColor: color.line },
  });
}
const day = { color: light, s: styles(light) };
const night = { color: dark, s: styles(dark) };
