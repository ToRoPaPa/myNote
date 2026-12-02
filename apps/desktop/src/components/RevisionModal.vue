<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { NoteRevision } from '@mynote/shared';
import { History, Plus, RotateCcw, X } from 'lucide-vue-next';
import { formatRelativeTimeZh, sanitizeHtml } from '@/utils/content';

const props = defineProps<{
  open: boolean;
  revisions: NoteRevision[];
  loading: boolean;
}>();

const emit = defineEmits<{
  close: [];
  createSnapshot: [];
  restore: [revision: NoteRevision];
}>();

const selectedId = ref<string | null>(null);

watch(
  () => props.revisions,
  (list) => {
    if (list.length > 0 && !list.some((r) => r.id === selectedId.value)) {
      selectedId.value = list[0].id;
    } else if (list.length === 0) {
      selectedId.value = null;
    }
  },
  { immediate: true },
);

const selectedRevision = computed(
  () => props.revisions.find((r) => r.id === selectedId.value) ?? null,
);

const safePreviewHtml = computed(() =>
  selectedRevision.value ? sanitizeHtml(selectedRevision.value.contentHtml) : '',
);
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 backdrop-blur-[1px] p-4"
      @mousedown.self="emit('close')"
    >
      <div class="w-full max-w-3xl h-[75vh] flex flex-col rounded-2xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-2xl overflow-hidden">
        <header class="flex items-center justify-between border-b border-neutral-200 dark:border-neutral-800 px-5 py-3.5">
          <div class="flex items-center gap-2">
            <History class="h-4 w-4 text-indigo-500" />
            <h3 class="text-sm font-semibold">筆記版本歷史</h3>
          </div>
          <div class="flex items-center gap-2">
            <button
              type="button"
              class="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-indigo-700"
              @click="emit('createSnapshot')"
            >
              <Plus class="h-3.5 w-3.5" />
              <span>建立新快照</span>
            </button>
            <button
              type="button"
              class="rounded-lg p-1.5 text-neutral-400 hover:bg-neutral-100 dark:hover:bg-neutral-800 hover:text-neutral-700 dark:hover:text-neutral-200"
              @click="emit('close')"
            >
              <X class="h-4 w-4" />
            </button>
          </div>
        </header>

        <div class="flex-1 min-h-0 flex">
          <aside class="w-60 border-r border-neutral-200 dark:border-neutral-800 overflow-y-auto p-2 space-y-1">
            <div v-if="loading" class="p-3 text-xs text-neutral-500">載入歷史版本中…</div>
            <div v-else-if="revisions.length === 0" class="p-3 text-xs text-neutral-500 leading-relaxed">
              尚無歷史快照，點擊右上角「建立新快照」可手動保存目前版本。
            </div>
            <button
              v-for="rev in revisions"
              :key="rev.id"
              type="button"
              class="w-full text-left rounded-xl px-3 py-2 text-xs transition"
              :class="
                selectedId === rev.id
                  ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 font-medium'
                  : 'hover:bg-neutral-100 dark:hover:bg-neutral-800/70 text-neutral-700 dark:text-neutral-300'
              "
              @click="selectedId = rev.id"
            >
              <div class="truncate">{{ rev.title || '未命名筆記' }}</div>
              <div class="mt-0.5 text-[11px] text-neutral-500">
                {{ formatRelativeTimeZh(rev.createdAt) }}
              </div>
            </button>
          </aside>

          <section class="flex-1 min-w-0 flex flex-col">
            <div v-if="selectedRevision" class="flex-1 min-h-0 flex flex-col">
              <div class="flex items-center justify-between border-b border-neutral-200 dark:border-neutral-800 px-5 py-2.5 bg-neutral-50/70 dark:bg-neutral-900/60">
                <div class="truncate text-sm font-semibold">
                  {{ selectedRevision.title || '未命名筆記' }}
                </div>
                <button
                  type="button"
                  class="inline-flex items-center gap-1.5 rounded-lg border border-indigo-200 dark:border-indigo-800 bg-indigo-50 dark:bg-indigo-950/50 px-3 py-1 text-xs font-medium text-indigo-700 dark:text-indigo-300 hover:bg-indigo-100 dark:hover:bg-indigo-900/60"
                  @click="emit('restore', selectedRevision)"
                >
                  <RotateCcw class="h-3.5 w-3.5" />
                  <span>還原此版本</span>
                </button>
              </div>
              <div
                class="flex-1 overflow-y-auto p-5 prose prose-sm dark:prose-invert max-w-none tiptap-editor"
              >
                <div class="ProseMirror" v-html="safePreviewHtml || '<p>（空白內容）</p>'" />
              </div>
            </div>
            <div v-else class="flex-1 flex items-center justify-center text-xs text-neutral-500">
              請從左側選擇一個版本進行預覽
            </div>
          </section>
        </div>
      </div>
    </div>
  </Teleport>
</template>
