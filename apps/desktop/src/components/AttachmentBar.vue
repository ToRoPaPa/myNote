<script setup lang="ts">
import { ref } from 'vue';
import { save } from '@tauri-apps/plugin-dialog';
import type { AttachmentWithUrl } from '@mynote/shared';
import {
  ChevronDown,
  ChevronUp,
  Download,
  FileText,
  ImagePlus,
  Paperclip,
  Trash2,
} from 'lucide-vue-next';
import { exportAttachmentToPath } from '@/api/tauri';
import { useUiStore } from '@/stores/ui';
import { formatFileSizeZh, toWebviewMediaUrl } from '@/utils/content';

const props = defineProps<{
  attachments: AttachmentWithUrl[];
  editable: boolean;
}>();

const emit = defineEmits<{
  insertImage: [attachment: AttachmentWithUrl];
  previewPdf: [id: string];
  previewImage: [src: string, alt: string];
  remove: [id: string];
}>();

const uiStore = useUiStore();
const expanded = ref(false);

async function handleSaveAs(att: AttachmentWithUrl) {
  try {
    const targetPath = await save({
      title: '另存附件檔案',
      defaultPath: att.filename,
    });
    if (!targetPath) return;
    await exportAttachmentToPath(att.id, targetPath);
    uiStore.showToast(`已儲存「${att.filename}」`, 'success');
  } catch (err) {
    uiStore.showToast(
      `另存失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}
</script>

<template>
  <section
    v-if="attachments.length > 0"
    class="shrink-0 border-t border-[var(--border-subtle)] bg-[var(--surface-list)]"
  >
    <button
      type="button"
      class="w-full px-5 py-2 flex items-center justify-between text-xs font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
      @click="expanded = !expanded"
    >
      <div class="flex items-center gap-1.5">
        <Paperclip class="h-3.5 w-3.5 text-[var(--accent)]" />
        <span>本篇附件（{{ attachments.length }}）</span>
      </div>
      <ChevronDown v-if="expanded" class="h-3.5 w-3.5" />
      <ChevronUp v-else class="h-3.5 w-3.5" />
    </button>

    <div
      v-if="expanded"
      class="px-5 pb-3 pt-1 flex flex-wrap gap-2 max-h-44 overflow-y-auto"
    >
      <div
        v-for="att in attachments"
        :key="att.id"
        class="group flex items-center gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] px-2.5 py-1.5 text-xs"
      >
        <button
          v-if="att.mimeType.startsWith('image/')"
          type="button"
          class="h-8 w-8 shrink-0 overflow-hidden rounded-lg border border-[var(--border-subtle)] cursor-pointer"
          title="預覽圖片"
          @click="emit('previewImage', toWebviewMediaUrl(att.mediaUrl), att.filename)"
        >
          <img
            :src="toWebviewMediaUrl(att.mediaUrl)"
            :alt="att.filename"
            class="h-full w-full object-cover"
          />
        </button>
        <button
          v-else-if="att.mimeType === 'application/pdf'"
          type="button"
          class="rounded p-1 text-[var(--accent)]"
          title="閱讀 PDF 原檔"
          @click="emit('previewPdf', att.id)"
        >閱讀 PDF</button>
        <div
          v-else
          class="h-8 w-8 shrink-0 rounded-lg bg-[var(--surface-subtle)] flex items-center justify-center text-[var(--ink-muted)]"
        >
          <FileText class="h-4 w-4" />
        </div>

        <div class="min-w-0 max-w-44">
          <div class="truncate font-medium text-[var(--ink-primary)]">
            {{ att.filename }}
          </div>
          <div class="text-[11px] text-[var(--ink-muted)]">
            {{ formatFileSizeZh(att.sizeBytes) }}
          </div>
        </div>

        <div class="flex items-center gap-0.5 ml-1">
          <button
            v-if="editable && att.mimeType.startsWith('image/')"
            type="button"
            class="rounded p-1 text-[var(--ink-muted)] hover:text-[var(--accent)] cursor-pointer"
            title="插入至筆記內文"
            @click="emit('insertImage', att)"
          >
            <ImagePlus class="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            class="rounded p-1 text-[var(--ink-muted)] hover:text-[var(--accent)] cursor-pointer"
            title="另存檔案"
            @click="handleSaveAs(att)"
          >
            <Download class="h-3.5 w-3.5" />
          </button>
          <button
            v-if="editable"
            type="button"
            class="rounded p-1 text-[var(--ink-muted)] hover:text-rose-500 cursor-pointer"
            title="移除附件"
            @click="emit('remove', att.id)"
          >
            <Trash2 class="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  </section>
</template>
