<script setup lang="ts">
import { nextTick, ref, watch } from 'vue';
import { X } from 'lucide-vue-next';

export interface ModalConfig {
  mode: 'input' | 'confirm';
  title: string;
  description?: string;
  placeholder?: string;
  initialValue?: string;
  confirmLabel?: string;
  danger?: boolean;
}

const props = defineProps<{
  open: boolean;
  config: ModalConfig | null;
}>();

const emit = defineEmits<{
  close: [];
  confirm: [value: string];
}>();

const value = ref('');
const inputEl = ref<HTMLInputElement | null>(null);

watch(
  () => [props.open, props.config],
  async ([isOpen]) => {
    if (isOpen && props.config) {
      value.value = props.config.initialValue ?? '';
      if (props.config.mode === 'input') {
        await nextTick();
        inputEl.value?.focus();
        inputEl.value?.select();
      }
    }
  },
);

function submit() {
  if (!props.config) return;
  if (props.config.mode === 'input' && !value.value.trim()) return;
  emit('confirm', value.value.trim());
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open && config"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 backdrop-blur-[1px] p-4"
      @mousedown.self="emit('close')"
    >
      <div class="w-full max-w-sm rounded-2xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-xl p-5 space-y-4">
        <div class="flex items-start justify-between gap-2">
          <div>
            <h3 class="text-base font-semibold text-neutral-900 dark:text-neutral-100">
              {{ config.title }}
            </h3>
            <p v-if="config.description" class="mt-1 text-xs text-neutral-500 dark:text-neutral-400">
              {{ config.description }}
            </p>
          </div>
          <button
            type="button"
            class="rounded-lg p-1 text-neutral-400 hover:text-neutral-700 dark:hover:text-neutral-200"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </button>
        </div>

        <form @submit.prevent="submit" class="space-y-4">
          <input
            v-if="config.mode === 'input'"
            ref="inputEl"
            v-model="value"
            type="text"
            :placeholder="config.placeholder ?? '請輸入內容…'"
            class="w-full rounded-xl border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-800 px-3 py-2 text-sm focus:outline-none focus:ring-2 focus:ring-indigo-500"
          />

          <div class="flex justify-end gap-2">
            <button
              type="button"
              class="rounded-xl px-3.5 py-1.5 text-sm text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800"
              @click="emit('close')"
            >
              取消
            </button>
            <button
              type="submit"
              class="rounded-xl px-4 py-1.5 text-sm font-medium text-white transition"
              :class="
                config.danger
                  ? 'bg-rose-600 hover:bg-rose-700'
                  : 'bg-indigo-600 hover:bg-indigo-700'
              "
            >
              {{ config.confirmLabel ?? '確認' }}
            </button>
          </div>
        </form>
      </div>
    </div>
  </Teleport>
</template>
