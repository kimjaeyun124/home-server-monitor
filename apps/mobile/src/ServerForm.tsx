import { useEffect, useRef, useState } from 'react';
import {
  ActivityIndicator,
  KeyboardAvoidingView,
  Modal,
  Platform,
  ScrollView,
  Text,
  TextInput,
  View,
} from 'react-native';
import { SafeAreaView } from 'react-native-safe-area-context';
import { ArrowRight, X, LockKeyhole } from 'lucide-react-native';
import { getSnapshot, normalizeAddress, type Profile } from './agent';
import { Button, IconButton, Notice, useUI } from './ui';

export default function ServerForm({
  existing,
  save,
  close,
}: {
  existing: Profile[];
  save: (p: Profile) => Promise<void>;
  close: () => void;
}) {
  const { s, color } = useUI();
  const [name, setName] = useState(''),
    [address, setAddress] = useState(''),
    [token, setToken] = useState('');
  const [error, setError] = useState(''),
    [busy, setBusy] = useState(false);
  const pending = useRef<AbortController | null>(null);
  useEffect(() => () => pending.current?.abort(), []);
  async function connect() {
    if (pending.current) return;
    setError('');
    const controller = new AbortController();
    pending.current = controller;
    setBusy(true);
    try {
      if (!name.trim() || !token.trim()) throw new Error('서버 이름과 접근 토큰을 입력해 주세요.');
      const url = normalizeAddress(address);
      if (existing.some((p) => p.address === url)) throw new Error('이미 등록한 주소입니다.');
      const profile = {
        id: Date.now().toString(36) + '-' + Math.random().toString(36).slice(2),
        name: name.trim(),
        address: url,
        token: token.trim(),
      };
      await getSnapshot(profile, controller.signal);
      if (!controller.signal.aborted) await save(profile);
    } catch (e) {
      if (!controller.signal.aborted) setError(e instanceof Error ? e.message : '서버 등록에 실패했습니다.');
    } finally {
      pending.current = null;
      if (!controller.signal.aborted) setBusy(false);
    }
  }
  const cancel = () => {
    if (!busy) close();
  };
  return (
    <Modal visible animationType="slide" presentationStyle="pageSheet" onRequestClose={cancel}>
      <SafeAreaView style={s.page}>
        <View style={s.toolbar}>
          <Text style={s.sectionTitle}>서버 추가</Text>
          {busy ? <ActivityIndicator /> : <IconButton label="닫기" icon={X} onPress={cancel} />}
        </View>
        <KeyboardAvoidingView behavior={Platform.OS === 'ios' ? 'padding' : undefined} style={{ flex: 1 }}>
          <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={[s.body, { maxWidth: 580 }]}>
            <Text style={s.muted}>홈서버에 설치한 에이전트의 HTTPS 주소와 접근 토큰을 입력하세요.</Text>
            <View style={[s.card, { gap: 20 }]}>
              <View style={s.fieldGroup}>
                <Text style={s.name}>서버 이름</Text>
                <TextInput
                  style={s.field}
                  accessibilityLabel="서버 이름"
                  placeholder="예: 거실 홈서버"
                  placeholderTextColor={color.muted}
                  value={name}
                  onChangeText={setName}
                  maxLength={50}
                  editable={!busy}
                />
              </View>
              <View style={s.fieldGroup}>
                <Text style={s.name}>에이전트 주소</Text>
                <TextInput
                  style={s.field}
                  accessibilityLabel="에이전트 주소"
                  placeholder="https://home.example.net"
                  placeholderTextColor={color.muted}
                  autoCorrect={false}
                  autoCapitalize="none"
                  keyboardType="url"
                  maxLength={512}
                  value={address}
                  onChangeText={setAddress}
                  editable={!busy}
                />
              </View>
              <View style={s.fieldGroup}>
                <Text style={s.name}>접근 토큰</Text>
                <TextInput
                  style={s.field}
                  accessibilityLabel="접근 토큰"
                  placeholder="HSM_AUTH_TOKEN"
                  placeholderTextColor={color.muted}
                  secureTextEntry
                  autoCapitalize="none"
                  autoCorrect={false}
                  maxLength={1024}
                  value={token}
                  onChangeText={setToken}
                  editable={!busy}
                  onSubmitEditing={() => void connect()}
                />
              </View>
            </View>
            <View style={s.row}>
              <LockKeyhole size={15} color={color.muted} />
              <Text style={[s.small, { flex: 1 }]}>연결 확인 후 이 기기의 보안 저장소에 보관합니다.</Text>
            </View>
            {!!error && <Notice text={error} />}
            <Button
              label={busy ? '연결 확인 중' : '연결하고 저장'}
              busy={busy}
              icon={ArrowRight}
              onPress={() => void connect()}
            />
          </ScrollView>
        </KeyboardAvoidingView>
      </SafeAreaView>
    </Modal>
  );
}
