<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue';
import type { PDFDocumentProxy, PDFDocumentLoadingTask, RenderTask } from 'pdfjs-dist/types/src/display/api';
import type { AttachmentWithUrl, Note } from '@mynote/shared';
import { getPdfOcr, googleOcrPdfPage, readPdfAttachment } from '@/api/tauri';
import { useNotesStore } from '@/stores/notes';
import { useUiStore } from '@/stores/ui';
import { loadPdf, renderPdfPageForOcr } from '@/utils/pdf';

const props = defineProps<{ attachment: AttachmentWithUrl; initialPage?: number }>();
const notes = useNotesStore();
const ui = useUiStore();
const doc = shallowRef<PDFDocumentProxy | null>(null);
const container = ref<HTMLDivElement | null>(null);
const pageNumber = ref(1);
const error = ref('');
const rendering = ref(false);
let disposed = false;
let loading: PDFDocumentLoadingTask | undefined;

const recognized = shallowRef<Note | null>(null);
const recognizing = ref(false);
const ocrMessage = ref('');
const cachedLoading = ref(false);

watch(pageNumber, async (page, _, onCleanup) => {
  let current = true;
  onCleanup(() => { current = false; });
  recognized.value = null;
  ocrMessage.value = '';
  cachedLoading.value = true;
  try {
    const note = await getPdfOcr(props.attachment.id, page);
    if (current) recognized.value = note;
  } catch (err) {
    if (current) ocrMessage.value = String(err);
  } finally {
    if (current) cachedLoading.value = false;
  }
}, { immediate: true });

async function recognize() {
  if (!doc.value || recognizing.value || recognized.value || cachedLoading.value) return;
  const page = pageNumber.value;
  recognizing.value = true;
  ocrMessage.value = '';
  try {
    const jpeg = await renderPdfPageForOcr(doc.value, page);
    if (disposed) return;
    const result = await googleOcrPdfPage(props.attachment.id, page, jpeg);
    if (!disposed && pageNumber.value === page) {
      recognized.value = result.note;
      ocrMessage.value = result.warning ?? '';
    }
    if (disposed && result.warning) ui.showToast(result.warning, 'error');
    await notes.refreshAfterOcr();
  } catch (err) {
    if (!disposed) ocrMessage.value = String(err);
  } finally {
    recognizing.value = false;
  }
}

async function copyText() {
  if (!recognized.value) return;
  try {
    await navigator.clipboard.writeText(recognized.value.contentPlain);
  } catch {
    ocrMessage.value = '請選取下方文字並複製。';
  }
}

onMounted(async () => {
  try {
    const bytes = await readPdfAttachment(props.attachment.id);
    if (disposed) return;
    loading = await loadPdf(new Uint8Array(bytes));
    if (disposed) {
      await loading.destroy();
      return;
    }
    doc.value = await loading.promise;
    pageNumber.value = Math.max(1, Math.min(props.initialPage ?? 1, doc.value.numPages));
  } catch (err) {
    if (!disposed) error.value = String(err);
  }
});

watch([doc, pageNumber], async ([pdf, number], _, onCleanup) => {
  if (!pdf || !container.value) return;
  let cancelled = false;
  let task: RenderTask | undefined;
  onCleanup(() => {
    cancelled = true;
    task?.cancel();
  });
  error.value = '';
  rendering.value = true;
  container.value.replaceChildren();
  try {
    const page = await pdf.getPage(number);
    if (cancelled) return;
    const base = page.getViewport({ scale: 1 });
    const targetWidth = Math.max(800, container.value.clientWidth) * (window.devicePixelRatio || 1);
    const scale = Math.min(targetWidth / base.width, 4096 / Math.max(base.width, base.height));
    const viewport = page.getViewport({ scale });
    const canvas = document.createElement('canvas');
    canvas.width = Math.ceil(viewport.width);
    canvas.height = Math.ceil(viewport.height);
    canvas.className = 'block w-full h-auto';
    canvas.setAttribute('aria-label', `${props.attachment.filename} 第 ${number} 頁`);
    const context = canvas.getContext('2d');
    if (!context) throw new Error('無法建立 PDF 畫布');
    task = page.render({ canvasContext: context, viewport });
    await task.promise;
    if (!cancelled) container.value?.replaceChildren(canvas);
    page.cleanup();
  } catch (err) {
    if (!cancelled) error.value = String(err);
  } finally {
    if (!cancelled) rendering.value = false;
  }
});

onBeforeUnmount(() => {
  disposed = true;
  void loading?.destroy();
});
</script>

<template>
  <section class="flex min-w-0 flex-1 flex-col" aria-label="PDF 原檔">
    <div class="flex items-center justify-between gap-3 border-b border-[var(--border-subtle)] px-4 py-2 text-xs">
      <span class="truncate" :title="attachment.filename">{{ attachment.filename }}</span>
      <div v-if="doc" class="flex shrink-0 items-center gap-3">
        <button type="button" :disabled="recognizing || pageNumber <= 1" class="disabled:opacity-40" @click="pageNumber--">上一頁</button>
        <span>{{ pageNumber }} / {{ doc.numPages }}</span>
        <button type="button" :disabled="recognizing || pageNumber >= doc.numPages" class="disabled:opacity-40" @click="pageNumber++">下一頁</button>
      </div>
    </div>
    <div v-if="doc" class="border-b border-[var(--border-subtle)] px-4 py-2 text-xs">
      <div v-if="!recognized" class="flex flex-wrap items-center gap-2">
        <button type="button" :disabled="recognizing || cachedLoading || rendering"
          class="rounded-md bg-[var(--surface-hover)] px-2 py-1 text-[var(--accent)] disabled:opacity-50"
          @click="recognize">{{ recognizing ? '等待 Google 授權或辨識中…' : '用 Google 辨識本頁' }}</button>
        <span class="text-[var(--ink-muted)]">會將本頁影像傳送至 Google，辨識文字另存為同筆記本的一篇筆記。</span>
      </div>
      <details v-else open>
        <summary class="cursor-pointer">第 {{ pageNumber }} 頁辨識文字</summary>
        <div class="mt-1 flex items-start gap-2">
          <p class="max-h-28 flex-1 overflow-auto whitespace-pre-wrap select-text">{{ recognized.contentPlain }}</p>
          <button type="button" class="text-[var(--accent)]" @click="copyText">複製文字</button>
        </div>
      </details>
      <p v-if="ocrMessage" role="status" class="mt-1">{{ ocrMessage }}</p>
    </div>
    <p v-if="error" role="alert" class="p-3 text-sm text-rose-500">無法顯示 PDF：{{ error }}</p>
    <p v-else-if="!doc || rendering" role="status" class="p-2 text-xs">正在載入頁面…</p>
    <div class="min-h-0 flex-1 overflow-auto bg-[var(--surface-subtle)] p-3">
      <div ref="container" class="mx-auto max-w-5xl"></div>
    </div>
  </section>
</template>
