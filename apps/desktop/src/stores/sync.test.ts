import { createPinia, setActivePinia } from 'pinia';
import { beforeEach, expect, it, vi } from 'vitest';
import * as api from '@/api/tauri';
import { useSyncStore } from './sync';

vi.mock('@/api/tauri', () => ({
  reauthorizeGoogleDrive: vi.fn(),
  syncNow: vi.fn(),
  getSyncStatus: vi.fn(),
}));

beforeEach(() => {
  vi.resetAllMocks();
  setActivePinia(createPinia());
});

it('retries sync exactly once after interactive Drive authorization', async () => {
  const store = useSyncStore();
  const status = { ...store.status, provider: 'google_drive' as const, configured: true, unlocked: true };
  store.status = { ...status, lastError: 'Google 授權已失效' };
  vi.mocked(api.getSyncStatus).mockResolvedValue(status);
  const pending = store.reauthorizeGoogleDrive();
  expect(store.busy).toBe(true);
  expect(api.syncNow).not.toHaveBeenCalled();
  await store.reauthorizeGoogleDrive();
  await pending;
  expect(api.reauthorizeGoogleDrive).toHaveBeenCalledTimes(1);
  expect(api.syncNow).toHaveBeenCalledTimes(1);
  expect(store.status.lastError).toBeNull();
  expect(store.busy).toBe(false);
});

it('preserves the vault and pending changes when authorization is cancelled', async () => {
  const store = useSyncStore();
  store.status = { ...store.status, provider: 'google_drive', configured: true, unlocked: true, pendingCount: 3 };
  const before = { ...store.status };
  vi.mocked(api.reauthorizeGoogleDrive).mockRejectedValue(new Error('取消授權'));
  await expect(store.reauthorizeGoogleDrive()).rejects.toThrow('取消授權');
  expect(api.syncNow).not.toHaveBeenCalled();
  expect(store.status).toEqual(before);
  expect(store.busy).toBe(false);
});
