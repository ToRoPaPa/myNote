// @vitest-environment jsdom
import { createApp, nextTick } from 'vue';
import { createPinia } from 'pinia';
import { expect, it, vi } from 'vitest';
import { useSyncStore } from '@/stores/sync';
import SyncSettingsModal from './SyncSettingsModal.vue';

it('offers a direct desktop sign-in when Google access expires without disconnecting', async () => {
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  const pinia = createPinia();
  const sync = useSyncStore(pinia);
  sync.status = {
    ...sync.status, configured: true, unlocked: true, provider: 'google_drive',
    lastError: 'Token has been expired or revoked.',
  };
  sync.modalOpen = true;
  const login = vi.spyOn(sync, 'reauthorizeGoogleDrive').mockRejectedValue(new Error('已取消登入'));
  const disconnect = vi.spyOn(sync, 'disconnect');
  const app = createApp(SyncSettingsModal).use(pinia);
  const findLogin = () => Array.from(document.querySelectorAll('button'))
    .find(button => button.textContent?.trim() === '重新登入 Google 帳號');
  try {
    app.mount(document.createElement('div'));
    expect(document.body.textContent).toContain(sync.status.lastError);
    expect(findLogin()?.disabled).toBe(false);
    findLogin()!.click();
    await vi.waitFor(() => expect(document.body.textContent).toContain('已取消登入'));
    expect(login).toHaveBeenCalledOnce();
    expect(disconnect).not.toHaveBeenCalled();
    sync.status.syncing = true;
    await nextTick();
    expect(findLogin()?.disabled).toBe(true);
    sync.status.provider = 'cloudflare';
    await nextTick();
    expect(findLogin()).toBeUndefined();
  } finally {
    app.unmount();
    vi.unstubAllGlobals();
  }
});
