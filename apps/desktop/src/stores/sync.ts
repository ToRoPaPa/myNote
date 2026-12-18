import { ref } from 'vue';
import { defineStore } from 'pinia';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { SyncProgressEvent, SyncRunSummary, SyncStatus } from '@mynote/shared';
import * as api from '@/api/tauri';
import { useNotesStore } from './notes';
import { useUiStore } from './ui';

const DEFAULT_STATUS: SyncStatus = {
  configured: false,
  unlocked: false,
  syncing: false,
  autoSync: true,
  rememberUnlock: true,
  provider: null,
  accountEmail: null,
  serverUrl: null,
  lastSyncAt: null,
  lastError: null,
  pendingCount: 0,
  keyVersion: 1,
};

export const useSyncStore = defineStore('sync', () => {
  const status = ref<SyncStatus>({ ...DEFAULT_STATUS });
  const modalOpen = ref(false);
  const busy = ref(false);
  const lastSummary = ref<SyncRunSummary | null>(null);
  const progress = ref<SyncProgressEvent | null>(null);

  let unlisten: UnlistenFn | null = null;
  let unlistenProgress: UnlistenFn | null = null;
  let unlistenFailed: UnlistenFn | null = null;

  async function refreshStatus() {
    try {
      status.value = await api.getSyncStatus();
    } catch {
      // Ignore outside Tauri runtime
    }
  }

  async function init() {
    await refreshStatus();
    if (!unlistenProgress) {
      try {
        unlistenProgress = await listen<SyncProgressEvent>('sync-progress', (event) => {
          if (event.payload.phase === 'finalizing') {
            progress.value = null;
            status.value = { ...status.value, syncing: false };
            return;
          }
          progress.value = event.payload;
          status.value = { ...status.value, syncing: true };
        });
      } catch {
        // Running outside Tauri event system
      }
    }
    if (!unlisten) {
      try {
        unlisten = await listen<SyncRunSummary>('sync-updated', async (event) => {
          lastSummary.value = event.payload;
          progress.value = null;
          status.value = { ...status.value, syncing: false };
          await refreshStatus();
          const notesStore = useNotesStore();
          const uiStore = useUiStore();
          if (
            event.payload.pulled > 0 ||
            event.payload.conflicts > 0 ||
            event.payload.downloadedAttachments > 0
          ) {
            await notesStore.reloadAfterRemoteSync();
            if (event.payload.conflicts > 0) {
              uiStore.showToast(
                `偵測到 ${event.payload.conflicts} 筆編輯衝突，已自動建立衝突副本保留雙方內容`,
                'info',
                4200,
              );
            }
          }
        });
      } catch {
        // Running outside Tauri event system (e.g. unit test / browser)
      }
    }
    if (!unlistenFailed) {
      try {
        unlistenFailed = await listen<string>('sync-failed', async () => {
          progress.value = null;
          status.value = { ...status.value, syncing: false };
          await refreshStatus();
        });
      } catch {
        // Running outside Tauri event system
      }
    }
  }

  function cleanup() {
    if (unlisten) {
      unlisten();
      unlisten = null;
    }
    if (unlistenProgress) {
      unlistenProgress();
      unlistenProgress = null;
    }
    if (unlistenFailed) {
      unlistenFailed();
      unlistenFailed = null;
    }
  }

  async function checkServer(serverUrl: string) {
    return api.checkRemoteVault(serverUrl);
  }

  async function setupVault(
    serverUrl: string,
    setupToken: string,
    masterPassword: string,
  ) {
    busy.value = true;
    try {
      const res = await api.setupCloudVault(serverUrl, setupToken, masterPassword);
      status.value = res.status;
      return res.recoveryKey;
    } finally {
      busy.value = false;
    }
  }

  async function loginVault(
    serverUrl: string,
    masterPassword: string,
    deviceName?: string,
  ) {
    busy.value = true;
    try {
      status.value = await api.loginCloudVault(
        serverUrl,
        masterPassword,
        deviceName,
      );
    } finally {
      busy.value = false;
    }
  }

  async function getGoogleOAuthConfig() {
    return api.getGoogleOAuthConfig();
  }

  async function connectGoogleAccount(
    customClientId?: string,
    customClientSecret?: string,
  ) {
    busy.value = true;
    try {
      return await api.googleOAuthConnect(customClientId, customClientSecret);
    } finally {
      busy.value = false;
    }
  }

  async function reauthorizeGoogleDrive() {
    if (busy.value || status.value.syncing) return;
    busy.value = true;
    try {
      await api.reauthorizeGoogleDrive();
    } finally {
      busy.value = false;
    }
    return syncNow();
  }

  async function setupGoogleDriveVault(masterPassword: string) {
    busy.value = true;
    try {
      const res = await api.setupGoogleDriveVault(masterPassword);
      status.value = res.status;
      return res.recoveryKey;
    } finally {
      busy.value = false;
    }
  }

  async function loginGoogleDriveVault(masterPassword: string) {
    busy.value = true;
    try {
      status.value = await api.loginGoogleDriveVault(masterPassword);
    } finally {
      busy.value = false;
    }
  }

  async function unlockVault(masterPassword: string) {
    busy.value = true;
    try {
      status.value = await api.unlockLocalVault(masterPassword);
    } finally {
      busy.value = false;
    }
  }

  async function lockVault() {
    busy.value = true;
    try {
      status.value = await api.lockVault();
    } finally {
      busy.value = false;
    }
  }

  async function disconnect() {
    busy.value = true;
    try {
      status.value = await api.disconnectCloudSync();
      lastSummary.value = null;
    } finally {
      busy.value = false;
    }
  }

  async function toggleAutoSync(enabled: boolean) {
    status.value = await api.setAutoSync(enabled);
  }

  async function toggleRememberUnlock(enabled: boolean) {
    status.value = await api.setRememberUnlock(enabled);
  }

  async function syncNow() {
    if (busy.value) return null;
    busy.value = true;
    progress.value = null;
    status.value = { ...status.value, syncing: true };
    try {
      const summary = await api.syncNow();
      lastSummary.value = summary;
      await refreshStatus();
      return summary;
    } catch (err) {
      await refreshStatus();
      throw err;
    } finally {
      progress.value = null;
      busy.value = false;
    }
  }

  return {
    status,
    modalOpen,
    busy,
    lastSummary,
    progress,
    init,
    cleanup,
    refreshStatus,
    checkServer,
    setupVault,
    loginVault,
    getGoogleOAuthConfig,
    connectGoogleAccount,
    reauthorizeGoogleDrive,
    setupGoogleDriveVault,
    loginGoogleDriveVault,
    unlockVault,
    lockVault,
    disconnect,
    toggleAutoSync,
    toggleRememberUnlock,
    syncNow,
  };
});
