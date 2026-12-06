<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { ArrowDown, ArrowUp } from 'lucide-vue-next';

const props = defineProps<{
  notes: { id: string; title: string }[];
  busy: boolean;
  error: string | null;
}>();

const emit = defineEmits<{
  close: [];
  merge: [ids: string[], keepOriginals: boolean];
}>();

const dialog = ref<HTMLDialogElement | null>(null);
const ordered = ref([...props.notes]);
const keepOriginals = ref(true);

onMounted(() => dialog.value?.showModal());

function moveNote(index: number, direction: -1 | 1) {
  const next = index + direction;
  if (next < 0 || next >= ordered.value.length) return;
  const [note] = ordered.value.splice(index, 1);
  ordered.value.splice(next, 0, note);
}
</script>

<template>
  <dialog
    ref="dialog"
    aria-labelledby="merge-notes-title"
    class="m-auto max-h-[calc(100vh-2rem)] w-[calc(100%-2rem)] max-w-md overflow-y-auto rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] p-5 text-[var(--ink-primary)] shadow-2xl backdrop:bg-black/35 backdrop:backdrop-blur-[2px]"
    @cancel.prevent="!busy && emit('close')"
    @keydown.stop
  >
    <h2 id="merge-notes-title" class="text-base font-semibold">合併筆記</h2>
    <p class="mt-1 text-xs text-[var(--ink-muted)]">
      從上到下合併成一篇新筆記，放在第一篇的筆記本。
    </p>

    <ol class="my-4 max-h-64 divide-y divide-[var(--border-subtle)] overflow-y-auto rounded-xl border border-[var(--border-subtle)]">
      <li
        v-for="(note, index) in ordered"
        :key="note.id"
        class="flex items-center gap-2 bg-[var(--surface-subtle)] px-3 py-2 text-sm"
      >
        <span class="w-6 shrink-0 text-right text-xs tabular-nums text-[var(--ink-muted)]">{{ index + 1 }}.</span>
        <span class="min-w-0 flex-1 truncate" :title="note.title">{{ note.title }}</span>
        <button
          type="button"
          class="rounded p-1 text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-30"
          :disabled="busy || index === 0"
          :aria-label="`上移「${note.title}」`"
          title="上移"
          @click="moveNote(index, -1)"
        >
          <ArrowUp class="h-4 w-4" aria-hidden="true" />
        </button>
        <button
          type="button"
          class="rounded p-1 text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-30"
          :disabled="busy || index === ordered.length - 1"
          :aria-label="`下移「${note.title}」`"
          title="下移"
          @click="moveNote(index, 1)"
        >
          <ArrowDown class="h-4 w-4" aria-hidden="true" />
        </button>
      </li>
    </ol>

    <label class="mb-4 flex cursor-pointer items-start gap-2 text-sm">
      <input
        v-model="keepOriginals"
        type="checkbox"
        :disabled="busy"
        class="mt-0.5 h-4 w-4 shrink-0 accent-[var(--accent)]"
      />
      <span>
        保留原筆記
        <span class="mt-0.5 block text-xs text-[var(--ink-muted)]">
          取消勾選後，原筆記會在合併成功時移到垃圾桶，之後可還原。
        </span>
      </span>
    </label>

    <p v-if="error" role="alert" class="mb-3 text-xs text-rose-600 dark:text-rose-400">{{ error }}</p>

    <div class="flex justify-end gap-2">
      <button
        type="button"
        class="rounded-xl px-3.5 py-1.5 text-sm text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-50"
        :disabled="busy"
        @click="emit('close')"
      >
        取消
      </button>
      <button
        type="button"
        class="rounded-xl bg-[var(--accent)] px-4 py-1.5 text-sm font-medium text-white hover:bg-[var(--accent-hover)] disabled:opacity-50"
        :disabled="busy"
        @click="emit('merge', ordered.map((note) => note.id), keepOriginals)"
      >
        {{ busy ? '合併中…' : '合併為新筆記' }}
      </button>
    </div>
  </dialog>
</template>
