import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  InstallKind,
  UpdateCheckResult,
  UpdateDownloadProgress,
} from '@mynote/shared';
import * as api from '@/api/tauri';
import { useUiStore } from './ui';

const RELEASES_LATEST_URL = 'https://github.com/ToRoPaPa/myNote/releases/latest';

export function formatInstallKindLabel(kind: InstallKind | undefined): string {
  switch (kind) {
    case 'appimage':
      return 'Linux AppImage（支援一鍵自動更新）';
    case 'linux_package':
      return 'Linux 套件（.deb / .rpm，提示前往下載）';
    case 'windows':
      return 'Windows（支援一鍵自動更新）';
    case 'macos':
      return 'macOS（支援一鍵自動更新）';
    default:
      return '桌面版';
  }
}

export const useUpdaterStore = defineStore('updater', () => {
  const checking = ref(false);
  const installing = ref(false);
  const downloadedBytes = ref(0);
  const totalBytes = ref<number | null>(null);
  const info = ref<UpdateCheckResult | null>(null);
  const dismissedVersion = ref<string | null>(null);
  const error = ref<string | null>(null);

  let startupTimer: ReturnType<typeof setTimeout> | null = null;
  let unlistenProgress: UnlistenFn | null = null;
  let initialized = false;

  const hasUpdate = computed(() => Boolean(info.value?.available && info.value?.latestVersion));

  const showBanner = computed(() => {
    if (!hasUpdate.value || !info.value?.latestVersion) return false;
    return dismissedVersion.value !== info.value.latestVersion;
  });

  const progressPercent = computed(() => {
    if (!installing.value || !totalBytes.value || totalBytes.value <= 0) return null;
    return Math.min(100, Math.round((downloadedBytes.value / totalBytes.value) * 100));
  });

  async function init() {
    if (initialized) return;
    initialized = true;

    try {
      unlistenProgress = await listen<UpdateDownloadProgress>(
        'update-download-progress',
        (event) => {
          downloadedBytes.value = event.payload.downloaded;
          totalBytes.value = event.payload.total;
        },
      );
    } catch {
      // Ignore outside Tauri runtime
    }

    startupTimer = setTimeout(() => {
      void checkForUpdates(true);
    }, 4000);
  }

  function cleanup() {
    if (startupTimer) {
      clearTimeout(startupTimer);
      startupTimer = null;
    }
    if (unlistenProgress) {
      unlistenProgress();
      unlistenProgress = null;
    }
    initialized = false;
  }

  async function checkForUpdates(silent = false): Promise<UpdateCheckResult | null> {
    if (checking.value || installing.value) return info.value;
    checking.value = true;
    error.value = null;
    const uiStore = useUiStore();

    try {
      const res = await api.checkForUpdate();
      info.value = res;
      if (!silent && !res.available) {
        uiStore.showToast(`目前已是最新版本（v${res.currentVersion}）`, 'success');
      }
      return res;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      error.value = msg;
      if (!silent) {
        uiStore.showToast(`檢查更新失敗：${msg}`, 'error');
      }
      return null;
    } finally {
      checking.value = false;
    }
  }

  async function installUpdate() {
    if (installing.value || !info.value?.available) return;
    installing.value = true;
    downloadedBytes.value = 0;
    totalBytes.value = null;
    error.value = null;
    const uiStore = useUiStore();

    try {
      await api.installAvailableUpdate();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      error.value = msg;
      if (info.value) {
        info.value = { ...info.value, canSelfUpdate: false };
      }
      uiStore.showToast(`自動更新失敗，請改為手動下載：${msg}`, 'error', 5000);
    } finally {
      installing.value = false;
    }
  }

  async function openDownloadPage() {
    const target = info.value?.downloadUrl || RELEASES_LATEST_URL;
    try {
      await api.openExternalUrl(target);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      error.value = msg;
      useUiStore().showToast(`無法開啟下載頁面：${msg}`, 'error');
    }
  }

  function dismissBanner() {
    if (info.value?.latestVersion) {
      dismissedVersion.value = info.value.latestVersion;
    }
  }

  return {
    checking,
    installing,
    downloadedBytes,
    totalBytes,
    info,
    error,
    hasUpdate,
    showBanner,
    progressPercent,
    init,
    cleanup,
    checkForUpdates,
    installUpdate,
    openDownloadPage,
    dismissBanner,
  };
});
