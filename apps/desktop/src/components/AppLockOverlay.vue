<script setup lang="ts">
import { nextTick, ref, watch } from 'vue';
import { Lock, Unlock } from 'lucide-vue-next';
import appLogo from '@/assets/app-logo.png';
import { useUiStore } from '@/stores/ui';

const uiStore = useUiStore();
const passcode = ref('');
const error = ref<string | null>(null);
const busy = ref(false);
const inputEl = ref<HTMLInputElement | null>(null);

watch(
  () => uiStore.appLocked,
  async (locked) => {
    if (locked) {
      passcode.value = '';
      error.value = null;
      await nextTick();
      inputEl.value?.focus();
    }
  },
  { immediate: true },
);

async function handleUnlock() {
  if (!passcode.value || busy.value) return;
  busy.value = true;
  error.value = null;
  try {
    const ok = await uiStore.unlockApp(passcode.value);
    if (!ok) {
      error.value = '密碼錯誤，請重試';
      passcode.value = '';
      await nextTick();
      inputEl.value?.focus();
    }
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div
    v-if="uiStore.appLocked"
    class="fixed inset-0 z-50 flex items-center justify-center bg-neutral-100/95 dark:bg-neutral-950/95 backdrop-blur-md p-6"
  >
    <div class="w-full max-w-sm rounded-2xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-2xl p-6 space-y-5 text-center">
      <img
        :src="appLogo"
        alt="myNote"
        class="mx-auto h-12 w-12 rounded-2xl shadow-sm select-none"
        draggable="false"
      />

      <div class="space-y-1">
        <h2 class="text-base font-semibold flex items-center justify-center gap-1.5">
          <Lock class="h-4 w-4 text-amber-500" />
          <span>myNote 已上鎖</span>
        </h2>
        <p class="text-xs text-neutral-500">
          請輸入應用程式鎖定密碼以繼續檢視與編輯筆記
        </p>
      </div>

      <form class="space-y-3" @submit.prevent="handleUnlock">
        <input
          ref="inputEl"
          v-model="passcode"
          type="password"
          placeholder="輸入鎖定密碼…"
          class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3.5 py-2.5 text-sm text-center focus:outline-none focus:ring-2 focus:ring-indigo-500"
        />

        <p v-if="error" class="text-xs text-rose-600 dark:text-rose-400">
          {{ error }}
        </p>

        <button
          type="submit"
          :disabled="busy || !passcode"
          class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 py-2.5 text-sm font-medium text-white disabled:opacity-50 transition cursor-pointer"
        >
          <Unlock class="h-4 w-4" />
          <span>解鎖應用程式</span>
        </button>
      </form>
    </div>
  </div>
</template>
