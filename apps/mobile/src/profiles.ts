import * as SecureStore from 'expo-secure-store';
import { z } from 'zod';
import type { Profile } from './agent';

const directory = 'hsm.mobile.servers.v1';
const options = {
  keychainService: 'home-server-monitor.mobile',
  keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
};
const profileKey = (id: string) => 'hsm.mobile.server.' + id;
const schema = z.object({ ids: z.array(z.string().regex(/^[a-z0-9-]+$/)), active: z.string().nullable() });
const profileSchema = z.object({
  id: z.string(),
  name: z.string(),
  address: z.string().startsWith('https://'),
  token: z.string().min(1),
});
export type Library = { profiles: Profile[]; active: string | null };
export async function loadProfiles(): Promise<Library> {
  const raw = await SecureStore.getItemAsync(directory, options);
  if (!raw) return { profiles: [], active: null };
  const { ids, active } = schema.parse(JSON.parse(raw));
  const profiles: Profile[] = [];
  for (const id of ids) {
    const value = await SecureStore.getItemAsync(profileKey(id), options);
    if (value) profiles.push(profileSchema.parse(JSON.parse(value)));
  }
  return { profiles, active: profiles.some((p) => p.id === active) ? active : (profiles[0]?.id ?? null) };
}
export async function saveDirectory(next: Library) {
  await SecureStore.setItemAsync(
    directory,
    JSON.stringify({ ids: next.profiles.map((p) => p.id), active: next.active }),
    options,
  );
  return next;
}
export async function addProfile(library: Library, profile: Profile) {
  await SecureStore.setItemAsync(profileKey(profile.id), JSON.stringify(profile), options);
  try {
    return await saveDirectory({ profiles: [...library.profiles, profile], active: profile.id });
  } catch (error) {
    await SecureStore.deleteItemAsync(profileKey(profile.id), options);
    throw error;
  }
}
export async function removeProfile(library: Library, id: string) {
  const profiles = library.profiles.filter((p) => p.id !== id);
  // A stale index after interruption can be recovered by skipping the absent profile at load.
  await SecureStore.deleteItemAsync(profileKey(id), options);
  return saveDirectory({
    profiles,
    active: library.active === id ? (profiles[0]?.id ?? null) : library.active,
  });
}
