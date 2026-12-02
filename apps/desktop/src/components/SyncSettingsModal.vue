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

const viewMode = computed<'setup_or_login' | 'locked' | 'connected'>(() => {
  if (!syncStore.status.configured) return 'setup_or_login';
  if (!syncStore.status.unlocked) return 'locked';
  return 'connected';
});

const connectionSummary = computed(() => {
  if (syncStore.status.provider === 'google_drive') {
    return `Google Drive · ${syncStore.status.accountEmail ?? '已連結帳號'}`;
  }
  return syncStore.status.serverUrl
    ? `Cloudflare · ${syncStore.status.serverUrl}`
    : 'Cloudflare Workers';
});

const canConnectGoogle = computed(() => {
  return googleConfig.value.hasBuiltinClient || customClientId.value.trim().length > 0;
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
    uiStore.showToast('已完成 Google Drive 零知識加密保險庫初始化', 'success');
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
    uiStore.showToast('已完成零知識加密保險庫初始化', 'success');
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
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 backdrop-blur-[1px] p-4"
      @mousedown.self="!syncStore.busy && (syncStore.modalOpen = false)"
    >
      <div class="w-full max-w-md rounded-2xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-2xl p-5 space-y-4 max-h-[90vh] overflow-y-auto">
        <header class="flex items-start justify-between gap-2">
          <div class="flex items-center gap-2.5">
            <div class="flex h-8 w-8 items-center justify-center rounded-xl bg-indigo-50 dark:bg-indigo-950/70 text-indigo-600 dark:text-indigo-400">
              <Cloud class="h-4 w-4" />
            </div>
            <div>
              <h3 class="text-sm font-semibold">E2EE 雲端同步</h3>
              <p class="text-[11px] text-neutral-500">
                端對端加密（XChaCha20-Poly1305），支援 Google Drive 與 Cloudflare
              </p>
            </div>
          </div>
          <button
            type="button"
            class="rounded-lg p-1 text-neutral-400 hover:text-neutral-700 dark:hover:text-neutral-200 cursor-pointer"
            @click="syncStore.modalOpen = false"
          >
            <X class="h-4 w-4" />
          </button>
        </header>

        <!-- One-time Recovery Key Display after initial setup -->
        <div
          v-if="recoveryKeyOnce"
          class="rounded-xl border border-amber-300 dark:border-amber-800 bg-amber-50 dark:bg-amber-950/40 p-4 space-y-2.5 text-xs"
        >
          <div class="flex items-center gap-1.5 font-semibold text-amber-800 dark:text-amber-200">
            <KeyRound class="h-4 w-4" />
            <span>請立即備份您的救援金鑰（僅顯示這一次）</span>
          </div>
          <p class="text-amber-700 dark:text-amber-300 leading-relaxed">
            若未來忘記主密碼，這是唯一能救回加密筆記的憑證，請妥善保存於密碼管理器或離線紙本。
          </p>
          <div class="rounded-lg bg-white dark:bg-neutral-950 border border-amber-200 dark:border-amber-900 p-2.5 font-mono text-[11px] break-all select-all">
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
              class="rounded-lg border border-neutral-300 dark:border-neutral-700 px-3 py-1.5 font-medium hover:bg-neutral-100 dark:hover:bg-neutral-800 cursor-pointer"
              @click="recoveryKeyOnce = null"
            >
              我已保存完成
            </button>
          </div>
        </div>

        <!-- View 1: Not Configured -->
        <div v-else-if="viewMode === 'setup_or_login'" class="space-y-3.5">
          <!-- Provider Switcher Tabs -->
          <div class="grid grid-cols-2 gap-1 rounded-xl bg-neutral-100 dark:bg-neutral-800 p-1 text-xs">
            <button
              type="button"
              class="rounded-lg py-1.5 font-medium transition cursor-pointer"
              :class="
                activeTab === 'google_drive'
                  ? 'bg-white dark:bg-neutral-900 text-neutral-900 dark:text-neutral-100 shadow-xs'
                  : 'text-neutral-500 hover:text-neutral-800 dark:hover:text-neutral-200'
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
                  ? 'bg-white dark:bg-neutral-900 text-neutral-900 dark:text-neutral-100 shadow-xs'
                  : 'text-neutral-500 hover:text-neutral-800 dark:hover:text-neutral-200'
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
              <div class="rounded-xl bg-neutral-50 dark:bg-neutral-800/60 border border-neutral-200 dark:border-neutral-800 p-3 text-xs text-neutral-600 dark:text-neutral-300 leading-relaxed">
                加密筆記僅寫入您 Google Drive 專屬的「應用程式隱藏資料夾（appDataFolder）」，不會干擾日常檔案，Google 也無法解密筆記內容。
              </div>

              <button
                type="button"
                :disabled="syncStore.busy || !canConnectGoogle"
                class="w-full inline-flex items-center justify-center gap-2 rounded-xl bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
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
                  class="inline-flex items-center gap-1 text-[11px] text-neutral-500 hover:text-neutral-800 dark:hover:text-neutral-200 cursor-pointer"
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
                  class="mt-2 space-y-2 rounded-xl border border-neutral-200 dark:border-neutral-800 bg-neutral-50/70 dark:bg-neutral-800/40 p-3"
                >
                  <p class="text-[11px] text-neutral-500 leading-relaxed">
                    至 Google Cloud Console 建立「桌面應用程式」OAuth 2.0 用戶端（啟用 Google Drive API 與 <code class="font-mono">drive.appdata</code> 權限），貼上 Client ID 與 Client Secret 即可。
                  </p>
                  <input
                    v-model="customClientId"
                    type="text"
                    placeholder="Google OAuth Client ID (xxxx.apps.googleusercontent.com)"
                    class="w-full rounded-lg border border-neutral-300 dark:border-neutral-700 bg-white dark:bg-neutral-900 px-2.5 py-1.5 text-xs font-mono focus:outline-none focus:ring-2 focus:ring-indigo-500"
                  />
                  <input
                    v-model="customClientSecret"
                    type="password"
                    :placeholder="
                      googleConfig.hasCustomClientSecret
                        ? 'Google Client Secret（已儲存，留空維持原值）'
                        : 'Google Client Secret（桌面用戶端必填）'
                    "
                    class="w-full rounded-lg border border-neutral-300 dark:border-neutral-700 bg-white dark:bg-neutral-900 px-2.5 py-1.5 text-xs font-mono focus:outline-none focus:ring-2 focus:ring-indigo-500"
                  />
                </div>
              </div>
            </template>

            <!-- Google Authorized: Setup New Vault or Unlock Existing Vault -->
            <template v-else>
              <div class="flex items-center justify-between gap-2 rounded-xl border border-emerald-200 dark:border-emerald-900 bg-emerald-50/70 dark:bg-emerald-950/40 px-3 py-2 text-xs">
                <span class="text-emerald-800 dark:text-emerald-200 truncate">
                  已授權：{{ pendingGoogle.email }}
                </span>
                <button
                  type="button"
                  class="shrink-0 text-[11px] text-indigo-600 dark:text-indigo-400 hover:underline cursor-pointer"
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
                <div class="rounded-xl bg-indigo-50/70 dark:bg-indigo-950/40 px-3 py-2 text-xs text-indigo-700 dark:text-indigo-300">
                  此 Google Drive 尚未建立加密保險庫，請設定一個主密碼（至少 8 碼）用來加密您的所有筆記。
                </div>
                <input
                  v-model="masterPassword"
                  type="password"
                  placeholder="設定主密碼（至少 8 字元，切勿遺忘）"
                  class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
                />
                <input
                  v-model="confirmPassword"
                  type="password"
                  placeholder="再次確認主密碼"
                  class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
                />
                <button
                  type="submit"
                  :disabled="syncStore.busy"
                  class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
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
                <div class="rounded-xl bg-emerald-50 dark:bg-emerald-950/40 px-3 py-2 text-xs text-emerald-700 dark:text-emerald-300">
                  已偵測到雲端硬碟現有加密保險庫（v{{ pendingGoogle.keyVersion ?? 1 }}），請輸入主密碼以解鎖並同步筆記。
                </div>
                <input
                  v-model="masterPassword"
                  type="password"
                  placeholder="輸入主密碼"
                  class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
                />
                <button
                  type="submit"
                  :disabled="syncStore.busy || !masterPassword"
                  class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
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
              <label class="block text-xs font-medium text-neutral-600 dark:text-neutral-300">
                您的 Cloudflare Workers 網址
              </label>
              <div class="flex gap-2">
                <input
                  v-model="serverUrl"
                  type="text"
                  placeholder="https://mynote-sync-api.yourname.workers.dev"
                  class="flex-1 rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
                  @input="serverChecked = 'unknown'"
                />
                <button
                  type="button"
                  class="shrink-0 rounded-xl border border-neutral-300 dark:border-neutral-700 px-3 py-2 text-xs font-medium hover:bg-neutral-50 dark:hover:bg-neutral-800 cursor-pointer"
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
              <div class="rounded-xl bg-indigo-50/70 dark:bg-indigo-950/40 px-3 py-2 text-xs text-indigo-700 dark:text-indigo-300">
                此伺服器尚未初始化，請輸入您部署時設定的 <code class="font-mono">SETUP_TOKEN</code> 與主密碼（至少 8 碼）。
              </div>
              <input
                v-model="setupToken"
                type="password"
                placeholder="SETUP_TOKEN"
                class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
              />
              <input
                v-model="masterPassword"
                type="password"
                placeholder="設定主密碼（至少 8 字元，切勿遺忘）"
                class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
              />
              <input
                v-model="confirmPassword"
                type="password"
                placeholder="再次確認主密碼"
                class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
              />
              <button
                type="submit"
                :disabled="syncStore.busy"
                class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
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
              <div class="rounded-xl bg-emerald-50 dark:bg-emerald-950/40 px-3 py-2 text-xs text-emerald-700 dark:text-emerald-300">
                已偵測到現有加密保險庫，輸入主密碼即可登入並同步筆記。
              </div>
              <input
                v-model="masterPassword"
                type="password"
                placeholder="輸入主密碼"
                class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
              />
              <input
                v-model="deviceName"
                type="text"
                placeholder="裝置名稱（例如：Arch 筆電）"
                class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
              />
              <button
                type="submit"
                :disabled="syncStore.busy"
                class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium py-2.5 transition disabled:opacity-50 cursor-pointer"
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
          <div class="rounded-xl border border-neutral-200 dark:border-neutral-800 bg-neutral-50 dark:bg-neutral-800/60 p-3 text-xs space-y-1">
            <div class="flex items-center gap-1.5 font-medium text-neutral-700 dark:text-neutral-200">
              <Lock class="h-3.5 w-3.5 text-amber-500" />
              <span>保險庫目前已上鎖</span>
            </div>
            <div class="text-[11px] text-neutral-500 truncate">
              {{ connectionSummary }}
            </div>
          </div>

          <input
            v-model="masterPassword"
            type="password"
            placeholder="輸入主密碼以解鎖並同步…"
            class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-indigo-500"
          />

          <p class="text-[11px] text-neutral-500">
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
              class="inline-flex items-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 px-4 py-2 text-xs font-medium text-white disabled:opacity-50 cursor-pointer"
            >
              <Unlock class="h-3.5 w-3.5" />
              <span>解鎖保險庫</span>
            </button>
          </div>
        </form>

        <!-- View 3: Unlocked & Connected -->
        <div v-else class="space-y-3.5">
          <div class="rounded-xl border border-neutral-200 dark:border-neutral-800 bg-neutral-50 dark:bg-neutral-800/60 p-3.5 space-y-2 text-xs">
            <div class="flex items-center justify-between">
              <span class="inline-flex items-center gap-1.5 font-medium text-emerald-600 dark:text-emerald-400">
                <ShieldCheck class="h-4 w-4" />
                <span>保險庫已解鎖連線中</span>
              </span>
              <span class="text-[11px] text-neutral-400">
                v{{ syncStore.status.keyVersion }}
              </span>
            </div>
            <div class="text-[11px] text-neutral-500 truncate">
              {{ connectionSummary }}
            </div>
            <div class="flex items-center justify-between pt-1 text-[11px] text-neutral-500">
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

          <label class="flex items-center justify-between rounded-xl border border-neutral-200 dark:border-neutral-800 px-3.5 py-2.5 text-xs cursor-pointer">
            <span>自動背景雙向同步（編輯後約 4 秒自動加密上傳）</span>
            <input
              :checked="syncStore.status.autoSync"
              type="checkbox"
              class="h-4 w-4 accent-indigo-600"
              @change="
                syncStore.toggleAutoSync(
                  ($event.target as HTMLInputElement).checked,
                )
              "
            />
          </label>

          <label class="flex items-center justify-between rounded-xl border border-neutral-200 dark:border-neutral-800 px-3.5 py-2.5 text-xs cursor-pointer">
            <span>在此裝置記住解鎖狀態（重開程式自動解鎖同步）</span>
            <input
              :checked="syncStore.status.rememberUnlock"
              type="checkbox"
              class="h-4 w-4 accent-indigo-600"
              @change="
                syncStore.toggleRememberUnlock(
                  ($event.target as HTMLInputElement).checked,
                )
              "
            />
          </label>

          <div
            v-if="syncStore.status.lastError"
            class="rounded-xl bg-rose-50 dark:bg-rose-950/50 border border-rose-200 dark:border-rose-900 px-3 py-2 text-xs text-rose-700 dark:text-rose-200"
          >
            上次同步錯誤：{{ syncStore.status.lastError }}
          </div>

          <div class="flex items-center justify-between gap-2 pt-1">
            <div class="flex items-center gap-2">
              <button
                type="button"
                class="inline-flex items-center gap-1 rounded-xl border border-neutral-300 dark:border-neutral-700 px-3 py-1.5 text-xs hover:bg-neutral-50 dark:hover:bg-neutral-800 cursor-pointer"
                @click="syncStore.lockVault()"
              >
                <Lock class="h-3.5 w-3.5" />
                <span>上鎖</span>
              </button>
              <button
                type="button"
                class="inline-flex items-center gap-1 rounded-xl border border-rose-200 dark:border-rose-900 text-rose-600 px-3 py-1.5 text-xs hover:bg-rose-50 dark:hover:bg-rose-950/40 cursor-pointer"
                @click="handleDisconnect"
              >
                <CloudOff class="h-3.5 w-3.5" />
                <span>中斷連線</span>
              </button>
            </div>

            <button
              type="button"
              :disabled="syncStore.busy || syncStore.status.syncing"
              class="inline-flex items-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 px-4 py-1.5 text-xs font-medium text-white disabled:opacity-50 cursor-pointer"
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
          class="rounded-xl bg-rose-50 dark:bg-rose-950/50 border border-rose-200 dark:border-rose-900 px-3 py-2 text-xs text-rose-700 dark:text-rose-200"
        >
          {{ errorMsg }}
        </div>
      </div>
    </div>
  </Teleport>
</template>
