<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  Check,
  ChevronDown,
  ChevronUp,
  Cloud,
  CloudOff,
  Copy,
  KeyRound,
  Loader2,
  Lock,
  RefreshCw,
  ShieldCheck,
  Unlock,
  X,
} from 'lucide-vue-next';
import type {
  GoogleOAuthConfigStatus,
  GoogleOAuthConnectResult,
  SyncProvider,
} from '@mynote/shared';
import { useSyncStore } from '@/stores/sync';
import { useUiStore } from '@/stores/ui';
import { formatRelativeTimeZh } from '@/utils/content';

const syncStore = useSyncStore();
const uiStore = useUiStore();

const activeTab = ref<SyncProvider>('google_drive');

// Google Drive state
const googleConfig = ref<GoogleOAuthConfigStatus>({
  hasBuiltinClient: false,
  customClientId: null,
  hasCustomClientSecret: false,
});
const showAdvancedOAuth = ref(false);
const customClientId = ref('');
const customClientSecret = ref('');
const pendingGoogle = ref<GoogleOAuthConnectResult | null>(null);

// Cloudflare state
const serverUrl = ref('https://');
const serverChecked = ref<'unknown' | 'uninitialized' | 'initialized'>('unknown');
const setupToken = ref('');
const deviceName = ref('我的電腦');

// Shared Vault password & UI state
const masterPassword = ref('');
const confirmPassword = ref('');
const errorMsg = ref<string | null>(null);
const recoveryKeyOnce = ref<string | null>(null);
const copiedKey = ref(false);
const signingInAgain = ref(false);

const viewMode = computed<'setup_or_login' | 'locked' | 'connected'>(() => {
  if (!syncStore.status.configured) return 'setup_or_login';
  if (!syncStore.status.unlocked) return 'locked';
  return 'connected';
});

const providerInfo = computed(() => {
  if (syncStore.status.provider === 'google_drive') {
    return {
      label: 'Google Drive',
      detail: syncStore.status.accountEmail ?? '已連結 Google 帳號',
      badgeClass:
        'bg-sky-500/12 text-sky-700 dark:text-sky-300 border-sky-500/25',
    };
  }
  return {
    label: 'Cloudflare 自託管',
    detail: syncStore.status.serverUrl || 'Cloudflare Workers',
    badgeClass:
      'bg-amber-500/12 text-amber-700 dark:text-amber-300 border-amber-500/25',
  };
});

const canConnectGoogle = computed(() => {
  return googleConfig.value.hasBuiltinClient || customClientId.value.trim().length > 0;
});

const progressLabel = computed(() => {
  const p = syncStore.progress;
  if (!p) return '正在與雲端同步…';
  const stageMap: Record<string, string> = {
    pulling: '檢查／拉取雲端變更',
    uploading_attachments: '上傳加密附件',
    pushing_notes: '上傳筆記與分類資料',
    downloading_attachments: '下載雲端附件',
    finalizing: '完成同步中',
  };
  return stageMap[p.phase] ?? '正在與雲端同步…';
});

async function loadGoogleOAuthConfig() {
  try {
    const cfg = await syncStore.getGoogleOAuthConfig();
    googleConfig.value = cfg;
    customClientId.value = cfg.customClientId ?? '';
    if (!cfg.hasBuiltinClient && !cfg.customClientId) {
      showAdvancedOAuth.value = true;
    }
  } catch {
    // Ignore outside Tauri runtime
  }
}

watch(
  () => syncStore.modalOpen,
  (isOpen) => {
    if (isOpen) {
      errorMsg.value = null;
      copiedKey.value = false;
      if (syncStore.status.serverUrl) {
        serverUrl.value = syncStore.status.serverUrl;
      }
      void syncStore.refreshStatus();
      void loadGoogleOAuthConfig();
    } else {
      masterPassword.value = '';
      confirmPassword.value = '';
      setupToken.value = '';
      customClientSecret.value = '';
    }
  },
);

async function handleGoogleConnect() {
  errorMsg.value = null;
  try {
    const res = await syncStore.connectGoogleAccount(
      customClientId.value.trim() || undefined,
      customClientSecret.value.trim() || undefined,
    );
    pendingGoogle.value = res;
    masterPassword.value = '';
    confirmPassword.value = '';
    void loadGoogleOAuthConfig();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleGoogleSetup() {
  errorMsg.value = null;
  if (masterPassword.value !== confirmPassword.value) {
    errorMsg.value = '兩次輸入的主密碼不一致';
    return;
  }
  try {
    const rk = await syncStore.setupGoogleDriveVault(masterPassword.value);
    recoveryKeyOnce.value = rk;
    pendingGoogle.value = null;
    uiStore.showToast('已啟用 Google Drive 雲端同步', 'success');
    void handleSyncNow();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleGoogleLogin() {
  errorMsg.value = null;
  try {
    await syncStore.loginGoogleDriveVault(masterPassword.value);
    pendingGoogle.value = null;
    uiStore.showToast('已連結並解鎖 Google Drive 保險庫', 'success');
    void handleSyncNow();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleCheckServer() {
  errorMsg.value = null;
  try {
    const res = await syncStore.checkServer(serverUrl.value);
    serverChecked.value = res.initialized ? 'initialized' : 'uninitialized';
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleSetup() {
  errorMsg.value = null;
  if (masterPassword.value !== confirmPassword.value) {
    errorMsg.value = '兩次輸入的主密碼不一致';
    return;
  }
  try {
    const rk = await syncStore.setupVault(
      serverUrl.value,
      setupToken.value,
      masterPassword.value,
    );
    recoveryKeyOnce.value = rk;
    uiStore.showToast('已啟用 Cloudflare 雲端同步', 'success');
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleLogin() {
  errorMsg.value = null;
  try {
    await syncStore.loginVault(
      serverUrl.value,
      masterPassword.value,
      deviceName.value.trim() || undefined,
    );
    uiStore.showToast('已登入並解鎖雲端保險庫', 'success');
    void handleSyncNow();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleUnlock() {
  errorMsg.value = null;
  try {
    await syncStore.unlockVault(masterPassword.value);
    masterPassword.value = '';
    uiStore.showToast('保險庫已解鎖', 'success');
    void handleSyncNow();
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleSyncNow() {
  errorMsg.value = null;
  try {
    const res = await syncStore.syncNow();
    if (res) {
      uiStore.showToast(
        `同步完成：上傳 ${res.pushed}、下載 ${res.pulled} 筆`,
        'success',
      );
    }
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}

async function handleReauthorize() {
  errorMsg.value = null;
  signingInAgain.value = true;
  try {
    if (await syncStore.reauthorizeGoogleDrive()) {
      uiStore.showToast('已重新登入 Google 帳號並完成同步', 'success');
    }
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    signingInAgain.value = false;
  }
}

async function handleCopyRecovery() {
  if (!recoveryKeyOnce.value) return;
  await navigator.clipboard.writeText(recoveryKeyOnce.value);
  copiedKey.value = true;
  uiStore.showToast('已複製救援金鑰至剪貼簿', 'success');
}

async function handleDisconnect() {
  errorMsg.value = null;
  try {
    await syncStore.disconnect();
    serverChecked.value = 'unknown';
    pendingGoogle.value = null;
    recoveryKeyOnce.value = null;
    uiStore.showToast('已中斷雲端同步連線（本機筆記皆已保留）');
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  }
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="syncStore.modalOpen"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/35 backdrop-blur-[2px] p-4"
      @mousedown.self="!syncStore.busy && (syncStore.modalOpen = false)"
    >
      <div class="w-full max-w-md rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-2xl p-5 space-y-4 max-h-[90vh] overflow-y-auto">
        <header class="flex items-start justify-between gap-2">
          <div class="flex items-center gap-2.5">
            <div class="flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--accent-soft)] text-[var(--accent)]">
              <Cloud class="h-4 w-4" />
            </div>
            <div>
              <h3 class="text-sm font-semibold text-[var(--ink-primary)]">雲端同步</h3>
              <p class="text-[11px] text-[var(--ink-muted)]">
                自動加密備份並跨裝置同步，支援 Google Drive 與 Cloudflare
              </p>
            </div>
          </div>
          <button
            type="button"
            class="rounded-lg p-1 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] transition cursor-pointer"
            @click="syncStore.modalOpen = false"
          >
            <X class="h-4 w-4" />
          </button>
        </header>

        <!-- One-time Recovery Key Display after initial setup -->
        <div
          v-if="recoveryKeyOnce"
          class="rounded-xl border border-amber-500/30 bg-amber-500/10 p-4 space-y-2.5 text-xs"
        >
          <div class="flex items-center gap-1.5 font-semibold text-amber-800 dark:text-amber-200">
            <KeyRound class="h-4 w-4" />
            <span>請立即備份您的救援金鑰（僅顯示這一次）</span>
          </div>
          <p class="text-amber-700 dark:text-amber-300 leading-relaxed">
            若未來忘記主密碼，這是唯一能救回加密筆記的憑證，請妥善保存於密碼管理器或離線紙本。
          </p>
          <div class="rounded-lg bg-[var(--surface-editor)] border border-amber-500/25 p-2.5 font-mono text-[11px] text-[var(--ink-primary)] break-all select-all">
            {{ recoveryKeyOnce }}
          </div>
          <div class="flex justify-end gap-2">
            <button
              type="button"
              class="inline-flex items-center gap-1 rounded-lg bg-amber-600 hover:bg-amber-700 text-white px-3 py-1.5 font-medium cursor-pointer"
              @click="handleCopyRecovery"
            >
              <Check v-if="copiedKey" class="h-3.5 w-3.5" />
              <Copy v-else class="h-3.5 w-3.5" />
              <span>{{ copiedKey ? '已複製' : '複製救援金鑰' }}</span>
            </button>
            <button
              type="button"
              class="rounded-lg border border-[var(--border-subtle)] px-3 py-1.5 font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              @click="recoveryKeyOnce = null"
            >
              我已保存完成
            </button>
          </div>
        </div>

        <!-- View 1: Not Configured -->
        <div v-else-if="viewMode === 'setup_or_login'" class="space-y-3.5">
          <!-- Provider Switcher Tabs -->
          <div class="grid grid-cols-2 gap-1 rounded-xl bg-[var(--surface-subtle)] p-1 text-xs">
            <button
              type="button"
              class="rounded-lg py-1.5 font-medium transition cursor-pointer"
              :class="
                activeTab === 'google_drive'
                  ? 'bg-[var(--surface-elevated)] text-[var(--ink-primary)] shadow-xs'
                  : 'text-[var(--ink-muted)] hover:text-[var(--ink-primary)]'
              "
              @click="
                activeTab = 'google_drive';
                errorMsg = null;
              "
            >
              Google Drive（推薦）
            </button>
            <button
              type="button"
              class="rounded-lg py-1.5 font-medium transition cursor-pointer"
              :class="
                activeTab === 'cloudflare'
                  ? 'bg-[var(--surface-elevated)] text-[var(--ink-primary)] shadow-xs'
                  : 'text-[var(--ink-muted)] hover:text-[var(--ink-primary)]'
              "
              @click="
                activeTab = 'cloudflare';
                errorMsg = null;
              "
            >
              Cloudflare 自託管
            </button>
          </div>

          <!-- Tab A: Google Drive OAuth -->
          <div v-if="activeTab === 'google_drive'" class="space-y-3">
            <template v-if="!pendingGoogle">
              <div class="rounded-xl bg-[var(--surface-list)] border border-[var(--border-subtle)] p-3 text-xs text-[var(--ink-secondary)] leading-relaxed">
                加密筆記僅寫入您 Google Drive 專屬的「應用程式隱藏資料夾（appDataFolder）」，不會干擾日常檔案，Google 也無法解密筆記內容。若 Google 授權頁面出現權限勾選框，請務必勾選雲端硬碟專屬設定資料權限後再按「繼續」。
              </div>

              <button
                type="button"
                :disabled="syncStore.busy || !canConnectGoogle"
                class="w-full inline-flex items-center justify-center gap-2 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
                @click="handleGoogleConnect"
              >
                <Loader2 v-if="syncStore.busy" class="h-3.5 w-3.5 animate-spin" />
                <span>
                  {{
                    syncStore.busy
                      ? '等待瀏覽器完成 Google 授權…'
                      : '使用 Google 帳號登入'
                  }}
                </span>
              </button>

              <!-- Advanced OAuth Client ID / Secret -->
              <div class="pt-1">
                <button
                  type="button"
                  class="inline-flex items-center gap-1 text-[11px] text-[var(--ink-muted)] hover:text-[var(--ink-primary)] cursor-pointer"
                  @click="showAdvancedOAuth = !showAdvancedOAuth"
                >
                  <ChevronUp v-if="showAdvancedOAuth" class="h-3.5 w-3.5" />
                  <ChevronDown v-else class="h-3.5 w-3.5" />
                  <span>
                    進階：{{
                      googleConfig.hasBuiltinClient
                        ? '覆寫內建 Google OAuth Client ID'
                        : '設定 Google OAuth Client ID（本機開發 / 自建憑證）'
                    }}
                  </span>
                </button>

                <div
                  v-if="showAdvancedOAuth"
                  class="mt-2 space-y-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-list)] p-3"
                >
                  <p class="text-[11px] text-[var(--ink-muted)] leading-relaxed">
                    至 Google Cloud Console 建立「桌面應用程式」OAuth 2.0 用戶端（啟用 Google Drive API 與 <code class="font-mono">drive.appdata</code> 權限；若要使用 PDF 辨識，也請在 OAuth 同意畫面設定 <code class="font-mono">drive.file</code>），貼上 Client ID 與 Client Secret 即可。
                  </p>
                  <input
                    v-model="customClientId"
                    type="text"
                    placeholder="Google OAuth Client ID (xxxx.apps.googleusercontent.com)"
                    class="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] px-2.5 py-1.5 text-xs font-mono text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                  />
                  <input
                    v-model="customClientSecret"
                    type="password"
                    :placeholder="
                      googleConfig.hasCustomClientSecret
                        ? 'Google Client Secret（已儲存，留空維持原值）'
                        : 'Google Client Secret（桌面用戶端必填）'
                    "
                    class="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] px-2.5 py-1.5 text-xs font-mono text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                  />
                </div>
              </div>
            </template>

            <!-- Google Authorized: Setup New Vault or Unlock Existing Vault -->
            <template v-else>
              <div class="flex items-center justify-between gap-2 rounded-xl border border-emerald-500/25 bg-emerald-500/10 px-3 py-2 text-xs">
                <span class="text-emerald-700 dark:text-emerald-300 truncate">
                  已授權：{{ pendingGoogle.email }}
                </span>
                <button
                  type="button"
                  class="shrink-0 text-[11px] text-[var(--accent)] hover:underline cursor-pointer"
                  @click="
                    pendingGoogle = null;
                    masterPassword = '';
                    confirmPassword = '';
                  "
                >
                  切換帳號
                </button>
              </div>

              <form
                v-if="!pendingGoogle.vaultInitialized"
                class="space-y-3"
                @submit.prevent="handleGoogleSetup"
              >
                <div class="rounded-xl bg-[var(--accent-soft)] px-3 py-2 text-xs text-[var(--accent)]">
                  此 Google Drive 尚未建立加密保險庫，請設定一個主密碼（至少 8 碼）用來加密您的所有筆記。
                </div>
                <input
                  v-model="masterPassword"
                  type="password"
                  placeholder="設定主密碼（至少 8 字元，切勿遺忘）"
                  class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                />
                <input
                  v-model="confirmPassword"
                  type="password"
                  placeholder="再次確認主密碼"
                  class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                />
                <button
                  type="submit"
                  :disabled="syncStore.busy"
                  class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
                >
                  <Loader2 v-if="syncStore.busy" class="h-3.5 w-3.5 animate-spin" />
                  <span>初始化並啟用 Google Drive 加密同步</span>
                </button>
              </form>

              <form
                v-else
                class="space-y-3"
                @submit.prevent="handleGoogleLogin"
              >
                <div class="rounded-xl bg-emerald-500/10 px-3 py-2 text-xs text-emerald-700 dark:text-emerald-300">
                  已偵測到雲端硬碟現有加密保險庫（v{{ pendingGoogle.keyVersion ?? 1 }}），請輸入主密碼以解鎖並同步筆記。
                </div>
                <input
                  v-model="masterPassword"
                  type="password"
                  placeholder="輸入主密碼"
                  class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                />
                <button
                  type="submit"
                  :disabled="syncStore.busy || !masterPassword"
                  class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
                >
                  <Loader2 v-if="syncStore.busy" class="h-3.5 w-3.5 animate-spin" />
                  <span>解鎖並開始同步</span>
                </button>
              </form>
            </template>
          </div>

          <!-- Tab B: Cloudflare Workers -->
          <div v-else class="space-y-3.5">
            <div class="space-y-1.5">
              <label class="block text-xs font-medium text-[var(--ink-secondary)]">
                您的 Cloudflare Workers 網址
              </label>
              <div class="flex gap-2">
                <input
                  v-model="serverUrl"
                  type="text"
                  placeholder="https://mynote-sync-api.yourname.workers.dev"
                  class="flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                  @input="serverChecked = 'unknown'"
                />
                <button
                  type="button"
                  class="shrink-0 rounded-xl border border-[var(--border-subtle)] px-3 py-2 text-xs font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
                  @click="handleCheckServer"
                >
                  檢查伺服器
                </button>
              </div>
            </div>

            <form
              v-if="serverChecked === 'uninitialized'"
              class="space-y-3 pt-1"
              @submit.prevent="handleSetup"
            >
              <div class="rounded-xl bg-[var(--accent-soft)] px-3 py-2 text-xs text-[var(--accent)]">
                此伺服器尚未初始化，請輸入您部署時設定的 <code class="font-mono">SETUP_TOKEN</code> 與主密碼（至少 8 碼）。
              </div>
              <input
                v-model="setupToken"
                type="password"
                placeholder="SETUP_TOKEN"
                class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <input
                v-model="masterPassword"
                type="password"
                placeholder="設定主密碼（至少 8 字元，切勿遺忘）"
                class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <input
                v-model="confirmPassword"
                type="password"
                placeholder="再次確認主密碼"
                class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <button
                type="submit"
                :disabled="syncStore.busy"
                class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
              >
                <Loader2 v-if="syncStore.busy" class="h-3.5 w-3.5 animate-spin" />
                <span>初始化並啟用雲端加密同步</span>
              </button>
            </form>

            <form
              v-else-if="serverChecked === 'initialized'"
              class="space-y-3 pt-1"
              @submit.prevent="handleLogin"
            >
              <div class="rounded-xl bg-emerald-500/10 px-3 py-2 text-xs text-emerald-700 dark:text-emerald-300">
                已偵測到現有加密保險庫，輸入主密碼即可登入並同步筆記。
              </div>
              <input
                v-model="masterPassword"
                type="password"
                placeholder="輸入主密碼"
                class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <input
                v-model="deviceName"
                type="text"
                placeholder="裝置名稱（例如：Arch 筆電）"
                class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <button
                type="submit"
                :disabled="syncStore.busy"
                class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
              >
                <Loader2 v-if="syncStore.busy" class="h-3.5 w-3.5 animate-spin" />
                <span>登入並開始同步</span>
              </button>
            </form>
          </div>
        </div>

        <!-- View 2: Configured but Locked -->
        <form
          v-else-if="viewMode === 'locked'"
          class="space-y-3.5"
          @submit.prevent="handleUnlock"
        >
          <div class="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-list)] p-3 text-xs space-y-1.5">
            <div class="flex items-center justify-between gap-2">
              <div class="flex items-center gap-1.5 font-medium text-[var(--ink-primary)]">
                <Lock class="h-3.5 w-3.5 text-amber-500" />
                <span>同步已上鎖</span>
              </div>
              <span
                class="shrink-0 rounded-full border px-2 py-0.5 text-[11px] font-medium"
                :class="providerInfo.badgeClass"
              >
                {{ providerInfo.label }}
              </span>
            </div>
            <div class="text-[11px] text-[var(--ink-muted)] truncate">
              同步位置：{{ providerInfo.detail }}
            </div>
          </div>

          <input
            v-model="masterPassword"
            type="password"
            placeholder="輸入主密碼以解鎖並同步…"
            class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-sm text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
          />

          <p class="text-[11px] text-[var(--ink-muted)]">
            {{
              syncStore.status.rememberUnlock
                ? '解鎖後將記住此裝置狀態，下次重開程式會自動解鎖同步（手動上鎖會立即清除）。'
                : '目前已關閉「記住此裝置解鎖」，每次重開程式後需手動輸入主密碼解鎖。'
            }}
          </p>

          <div class="flex items-center justify-between gap-2">
            <button
              type="button"
              class="text-xs text-rose-500 hover:underline cursor-pointer"
              @click="handleDisconnect"
            >
              重設雲端連線
            </button>
            <button
              type="submit"
              :disabled="syncStore.busy || !masterPassword"
              class="inline-flex items-center gap-1.5 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] px-4 py-2 text-xs font-medium text-white disabled:opacity-50 transition cursor-pointer"
            >
              <Unlock class="h-3.5 w-3.5" />
              <span>解鎖保險庫</span>
            </button>
          </div>
        </form>

        <!-- View 3: Unlocked & Connected -->
        <div v-else class="space-y-3.5">
          <div class="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-list)] p-3.5 space-y-2 text-xs">
            <div class="flex items-center justify-between gap-2">
              <span class="inline-flex items-center gap-1.5 font-medium text-emerald-600 dark:text-emerald-400">
                <ShieldCheck class="h-4 w-4" />
                <span>已連線同步</span>
              </span>
              <span
                class="shrink-0 rounded-full border px-2 py-0.5 text-[11px] font-medium"
                :class="providerInfo.badgeClass"
              >
                {{ providerInfo.label }}
              </span>
            </div>
            <div class="text-[11px] text-[var(--ink-secondary)] truncate">
              同步位置：{{ providerInfo.detail }}
            </div>
            <div class="flex items-center justify-between pt-1 text-[11px] text-[var(--ink-muted)]">
              <span>
                上次同步：{{
                  syncStore.status.lastSyncAt
                    ? formatRelativeTimeZh(syncStore.status.lastSyncAt)
                    : '尚未同步'
                }}
              </span>
              <span>待上傳項目：{{ syncStore.status.pendingCount }}</span>
            </div>
          </div>

          <label class="flex items-center justify-between rounded-xl border border-[var(--border-subtle)] px-3.5 py-2.5 text-xs text-[var(--ink-primary)] cursor-pointer hover:bg-[var(--surface-hover)]/50 transition">
            <span>自動背景雙向同步（編輯後約 4 秒自動加密上傳）</span>
            <input
              :checked="syncStore.status.autoSync"
              type="checkbox"
              class="h-4 w-4 accent-[var(--accent)]"
              @change="
                syncStore.toggleAutoSync(
                  ($event.target as HTMLInputElement).checked,
                )
              "
            />
          </label>

          <label class="flex items-center justify-between rounded-xl border border-[var(--border-subtle)] px-3.5 py-2.5 text-xs text-[var(--ink-primary)] cursor-pointer hover:bg-[var(--surface-hover)]/50 transition">
            <span>在此裝置記住解鎖狀態（重開程式自動解鎖同步）</span>
            <input
              :checked="syncStore.status.rememberUnlock"
              type="checkbox"
              class="h-4 w-4 accent-[var(--accent)]"
              @change="
                syncStore.toggleRememberUnlock(
                  ($event.target as HTMLInputElement).checked,
                )
              "
            />
          </label>

          <div
            v-if="syncStore.status.syncing || syncStore.progress"
            class="space-y-2 rounded-xl bg-[var(--accent-soft)] border border-[var(--border-subtle)] px-3.5 py-2.5 text-xs text-[var(--accent)]"
          >
            <div class="flex items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0">
                <Loader2 class="h-3.5 w-3.5 animate-spin shrink-0" />
                <span class="font-medium truncate">{{ progressLabel }}</span>
              </div>
              <span class="shrink-0 tabular-nums font-medium">
                <template v-if="syncStore.progress && syncStore.progress.total > 0">
                  {{ syncStore.progress.completed }} / {{ syncStore.progress.total }} ·
                </template>
                {{ syncStore.progress?.percent ?? 0 }}%
              </span>
            </div>
            <div v-if="syncStore.progress?.detail" class="text-[11px] opacity-85 truncate">
              {{ syncStore.progress.detail }}
            </div>
            <div class="h-1.5 w-full overflow-hidden rounded-full bg-[var(--border-subtle)]">
              <div
                class="h-full bg-[var(--accent)] transition-all duration-150"
                :style="{ width: `${syncStore.progress?.percent ?? 5}%` }"
              />
            </div>
          </div>

          <div
            v-if="syncStore.status.lastError"
            class="rounded-xl bg-rose-500/10 border border-rose-500/25 px-3 py-2 text-xs text-rose-600 dark:text-rose-300"
          >
            上次同步錯誤：{{ syncStore.status.lastError }}
          </div>

          <button
            v-if="syncStore.status.provider === 'google_drive'"
            type="button"
            :disabled="syncStore.busy || syncStore.status.syncing"
            class="inline-flex w-full items-center justify-center gap-2 rounded-xl border border-[var(--accent)] px-3 py-2 text-xs font-medium text-[var(--accent)] hover:bg-[var(--accent-soft)] disabled:opacity-50 cursor-pointer"
            @click="handleReauthorize"
          >
            <Loader2 v-if="signingInAgain" class="h-4 w-4 animate-spin" />
            <RefreshCw v-else class="h-4 w-4" />
            {{ signingInAgain ? '正在重新登入並同步…' : '重新登入 Google 帳號' }}
          </button>

          <div class="flex items-center justify-between gap-2 pt-1">
            <div class="flex items-center gap-2">
              <button
                type="button"
                class="inline-flex items-center gap-1 rounded-xl border border-[var(--border-subtle)] px-3 py-1.5 text-xs text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
                :disabled="syncStore.busy"
                @click="syncStore.lockVault()"
              >
                <Lock class="h-3.5 w-3.5" />
                <span>上鎖</span>
              </button>
              <button
                type="button"
                class="inline-flex items-center gap-1 rounded-xl border border-rose-500/25 text-rose-600 dark:text-rose-400 px-3 py-1.5 text-xs hover:bg-rose-500/10 transition cursor-pointer"
                :disabled="syncStore.busy"
                @click="handleDisconnect"
              >
                <CloudOff class="h-3.5 w-3.5" />
                <span>中斷連線</span>
              </button>
            </div>

            <button
              type="button"
              :disabled="syncStore.busy || syncStore.status.syncing"
              class="inline-flex items-center gap-1.5 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] px-4 py-1.5 text-xs font-medium text-white disabled:opacity-50 transition cursor-pointer"
              @click="handleSyncNow"
            >
              <RefreshCw
                class="h-3.5 w-3.5"
                :class="{ 'animate-spin': syncStore.busy || syncStore.status.syncing }"
              />
              <span>立即同步</span>
            </button>
          </div>
        </div>

        <div
          v-if="errorMsg"
          class="rounded-xl bg-rose-500/10 border border-rose-500/25 px-3 py-2 text-xs text-rose-600 dark:text-rose-300"
        >
          {{ errorMsg }}
        </div>
      </div>
    </div>
  </Teleport>
</template>
