<script setup lang="ts">
import { nextTick, ref, watch } from 'vue';
import { Globe, Loader2, X } from 'lucide-vue-next';
import type { ClipMode } from '@/utils/webclipper';

const props = defineProps<{
  open: boolean;
  busy: boolean;
  error: string | null;
}>();

const emit = defineEmits<{
  close: [];
  submit: [payload: { url: string; mode: ClipMode; localizeImages: boolean }];
}>();

const url = ref('');
const mode = ref<ClipMode>('readability');
const localizeImages = ref(true);
const inputEl = ref<HTMLInputElement | null>(null);

watch(
  () => props.open,
  async (isOpen) => {
    if (isOpen) {
      await nextTick();
      inputEl.value?.focus();
      inputEl.value?.select();
    }
  },
);

function handleSubmit() {
  const trimmed = url.value.trim();
  if (!trimmed || props.busy) return;
  const normalized = /^https?:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`;
  emit('submit', {
    url: normalized,
    mode: mode.value,
    localizeImages: localizeImages.value,
  });
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 backdrop-blur-[1px] p-4"
      @mousedown.self="!busy && emit('close')"
    >
      <div class="w-full max-w-md rounded-2xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-2xl p-5 space-y-4">
        <div class="flex items-start justify-between gap-2">
          <div class="flex items-center gap-2">
            <div class="flex h-8 w-8 items-center justify-center rounded-xl bg-indigo-50 dark:bg-indigo-950/70 text-indigo-600 dark:text-indigo-400">
              <Globe class="h-4 w-4" />
            </div>
            <div>
              <h3 class="text-sm font-semibold">從網址擷取網頁（Web Clipper）</h3>
              <p class="text-[11px] text-neutral-500">
                直接抓回本機儲存，可離線永久閱讀
              </p>
            </div>
          </div>
          <button
            type="button"
            :disabled="busy"
            class="rounded-lg p-1 text-neutral-400 hover:text-neutral-700 dark:hover:text-neutral-200 disabled:opacity-40"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </button>
        </div>

        <form @submit.prevent="handleSubmit" class="space-y-4">
          <div class="space-y-1.5">
            <label class="block text-xs font-medium text-neutral-600 dark:text-neutral-300">
              網頁網址
            </label>
            <input
              ref="inputEl"
              v-model="url"
              type="text"
              :disabled="busy"
              placeholder="https://example.com/article"
              class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-indigo-500 disabled:opacity-60"
            />
          </div>

          <div class="space-y-1.5">
            <label class="block text-xs font-medium text-neutral-600 dark:text-neutral-300">
              擷取模式
            </label>
            <div class="grid grid-cols-2 gap-2">
              <button
                type="button"
                :disabled="busy"
                class="rounded-xl border px-3 py-2 text-left text-xs transition cursor-pointer"
                :class="
                  mode === 'readability'
                    ? 'border-indigo-500 bg-indigo-50 dark:bg-indigo-950/50 text-indigo-700 dark:text-indigo-300 font-medium'
                    : 'border-neutral-200 dark:border-neutral-800 hover:bg-neutral-50 dark:hover:bg-neutral-800'
                "
                @click="mode = 'readability'"
              >
                <div>乾淨閱讀模式</div>
                <div class="mt-0.5 text-[11px] text-neutral-500 font-normal">
                  自動去除廣告與側邊欄
                </div>
              </button>
              <button
                type="button"
                :disabled="busy"
                class="rounded-xl border px-3 py-2 text-left text-xs transition cursor-pointer"
                :class="
                  mode === 'full'
                    ? 'border-indigo-500 bg-indigo-50 dark:bg-indigo-950/50 text-indigo-700 dark:text-indigo-300 font-medium'
                    : 'border-neutral-200 dark:border-neutral-800 hover:bg-neutral-50 dark:hover:bg-neutral-800'
                "
                @click="mode = 'full'"
              >
                <div>保留完整 HTML</div>
                <div class="mt-0.5 text-[11px] text-neutral-500 font-normal">
                  保留頁面原始內容架構
                </div>
              </button>
            </div>
          </div>

          <label class="flex items-center gap-2 text-xs text-neutral-700 dark:text-neutral-300 cursor-pointer select-none">
            <input
              v-model="localizeImages"
              type="checkbox"
              :disabled="busy"
              class="h-4 w-4 rounded accent-indigo-600"
            />
            <span>自動下載網頁圖片至本機（原站失效仍可查看）</span>
          </label>

          <div
            v-if="error"
            class="rounded-xl bg-rose-50 dark:bg-rose-950/50 border border-rose-200 dark:border-rose-900 px-3 py-2 text-xs text-rose-700 dark:text-rose-200"
          >
            {{ error }}
          </div>

          <div class="flex justify-end gap-2 pt-1">
            <button
              type="button"
              :disabled="busy"
              class="rounded-xl px-3.5 py-1.5 text-sm text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800 disabled:opacity-50"
              @click="emit('close')"
            >
              取消
            </button>
            <button
              type="submit"
              :disabled="busy || !url.trim()"
              class="inline-flex items-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 px-4 py-1.5 text-sm font-medium text-white disabled:opacity-50 transition cursor-pointer"
            >
              <Loader2 v-if="busy" class="h-4 w-4 animate-spin" />
              <span>{{ busy ? '擷取與下載中…' : '開始擷取' }}</span>
            </button>
          </div>
        </form>
      </div>
    </div>
  </Teleport>
</template>
