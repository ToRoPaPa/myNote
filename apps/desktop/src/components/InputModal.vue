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
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/35 backdrop-blur-[2px] p-4"
      @mousedown.self="emit('close')"
    >
      <div class="w-full max-w-sm rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-2xl p-5 space-y-4">
        <div class="flex items-start justify-between gap-2">
          <div>
            <h3 class="text-base font-semibold text-[var(--ink-primary)]">
              {{ config.title }}
            </h3>
            <p v-if="config.description" class="mt-1 text-xs text-[var(--ink-muted)]">
              {{ config.description }}
            </p>
          </div>
          <button
            type="button"
            class="rounded-lg p-1 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] transition cursor-pointer"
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
            class="w-full rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-sm text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
          />

          <div class="flex justify-end gap-2">
            <button
              type="button"
              class="rounded-xl px-3.5 py-1.5 text-sm text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] transition cursor-pointer"
              @click="emit('close')"
            >
              取消
            </button>
            <button
              type="submit"
              class="rounded-xl px-4 py-1.5 text-sm font-medium text-white transition cursor-pointer"
              :class="
                config.danger
                  ? 'bg-rose-600/90 hover:bg-rose-600'
                  : 'bg-[var(--accent)] hover:bg-[var(--accent-hover)]'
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
