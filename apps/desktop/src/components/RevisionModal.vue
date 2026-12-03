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
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/35 backdrop-blur-[2px] p-4"
      @mousedown.self="emit('close')"
    >
      <div class="w-full max-w-3xl h-[75vh] flex flex-col rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-2xl overflow-hidden">
        <header class="flex items-center justify-between border-b border-[var(--border-subtle)] px-5 py-3.5">
          <div class="flex items-center gap-2">
            <History class="h-4 w-4 text-[var(--accent)]" />
            <h3 class="text-sm font-semibold text-[var(--ink-primary)]">筆記版本歷史</h3>
          </div>
          <div class="flex items-center gap-2">
            <button
              type="button"
              class="inline-flex items-center gap-1.5 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] px-3 py-1.5 text-xs font-medium text-white transition cursor-pointer"
              @click="emit('createSnapshot')"
            >
              <Plus class="h-3.5 w-3.5" />
              <span>建立新快照</span>
            </button>
            <button
              type="button"
              class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
              @click="emit('close')"
            >
              <X class="h-4 w-4" />
            </button>
          </div>
        </header>

        <div class="flex-1 min-h-0 flex">
          <aside class="w-60 border-r border-[var(--border-subtle)] bg-[var(--surface-list)] overflow-y-auto p-2 space-y-1">
            <div v-if="loading" class="p-3 text-xs text-[var(--ink-muted)]">載入歷史版本中…</div>
            <div v-else-if="revisions.length === 0" class="p-3 text-xs text-[var(--ink-muted)] leading-relaxed">
              尚無歷史快照，點擊右上角「建立新快照」可手動保存目前版本。
            </div>
            <button
              v-for="rev in revisions"
              :key="rev.id"
              type="button"
              class="w-full text-left rounded-xl px-3 py-2 text-xs transition cursor-pointer"
              :class="
                selectedId === rev.id
                  ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-medium'
                  : 'hover:bg-[var(--surface-hover)] text-[var(--ink-secondary)]'
              "
              @click="selectedId = rev.id"
            >
              <div class="truncate text-[var(--ink-primary)]">{{ rev.title || '未命名筆記' }}</div>
              <div class="mt-0.5 text-[11px] text-[var(--ink-muted)]">
                {{ formatRelativeTimeZh(rev.createdAt) }}
              </div>
            </button>
          </aside>

          <section class="flex-1 min-w-0 flex flex-col bg-[var(--surface-editor)]">
            <div v-if="selectedRevision" class="flex-1 min-h-0 flex flex-col">
              <div class="flex items-center justify-between border-b border-[var(--border-subtle)] px-5 py-2.5 bg-[var(--surface-subtle)]">
                <div class="truncate text-sm font-semibold text-[var(--ink-primary)]">
                  {{ selectedRevision.title || '未命名筆記' }}
                </div>
                <button
                  type="button"
                  class="inline-flex items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--accent-soft)] px-3 py-1 text-xs font-medium text-[var(--accent)] hover:bg-[var(--surface-active)] transition cursor-pointer"
                  @click="emit('restore', selectedRevision)"
                >
                  <RotateCcw class="h-3.5 w-3.5" />
                  <span>還原此版本</span>
                </button>
              </div>
              <div
                class="flex-1 overflow-y-auto p-6 prose prose-sm dark:prose-invert max-w-none tiptap-editor"
              >
                <div class="ProseMirror" v-html="safePreviewHtml || '<p>（空白內容）</p>'" />
              </div>
            </div>
            <div v-else class="flex-1 flex items-center justify-center text-xs text-[var(--ink-muted)]">
              請從左側選擇一個版本進行預覽
            </div>
          </section>
        </div>
      </div>
    </div>
  </Teleport>
</template>
