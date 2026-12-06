<script setup lang="ts">
import { computed } from 'vue';
import { NodeViewWrapper, nodeViewProps } from '@tiptap/vue-3';
import { Maximize2, Trash2 } from 'lucide-vue-next';

const props = defineProps(nodeViewProps);

const src = computed(() => String(props.node.attrs.src ?? ''));
const alt = computed(() => String(props.node.attrs.alt ?? ''));
const title = computed(() =>
  props.node.attrs.title ? String(props.node.attrs.title) : undefined,
);
const canEdit = computed(() => props.editor.isEditable);

function handlePreview() {
  if (!src.value) return;
  const opts = props.extension.options as {
    onPreview?: (src: string, alt: string) => void;
  };
  opts.onPreview?.(src.value, alt.value);
}

function handleDelete() {
  if (!canEdit.value) return;
  const currentSrc = src.value;
  const opts = props.extension.options as {
    onDelete?: (src: string) => void;
  };
  props.deleteNode();
  if (currentSrc) {
    opts.onDelete?.(currentSrc);
  }
}
</script>

<template>
  <NodeViewWrapper
    as="div"
    class="mynote-image-wrapper group relative my-2.5 inline-block max-w-full align-top"
    :class="{ 'mynote-image-selected': props.selected }"
  >
    <img
      :src="src"
      :alt="alt"
      :title="title"
      draggable="true"
      data-drag-handle
      class="block max-w-full rounded-lg transition cursor-pointer"
      :class="
        props.selected
          ? 'ring-2 ring-[var(--accent)] ring-offset-2 ring-offset-[var(--surface-editor)]'
          : ''
      "
      @dblclick.stop="handlePreview"
    />

    <div
      class="absolute right-2 top-2 z-10 flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)]/92 px-1 py-1 shadow-md backdrop-blur-xs transition"
      :class="
        props.selected
          ? 'opacity-100 pointer-events-auto'
          : 'opacity-0 pointer-events-none group-hover:opacity-100 group-hover:pointer-events-auto'
      "
    >
      <button
        type="button"
        class="rounded-md p-1 text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] cursor-pointer"
        aria-label="放大預覽圖片"
        title="放大檢視（或雙擊圖片）"
        @mousedown.prevent.stop
        @click.stop="handlePreview"
      >
        <Maximize2 class="h-3.5 w-3.5" />
      </button>

      <button
        v-if="canEdit"
        type="button"
        class="rounded-md p-1 text-[var(--ink-secondary)] hover:bg-rose-500/15 hover:text-rose-600 dark:hover:text-rose-400 cursor-pointer"
        aria-label="刪除圖片"
        title="刪除圖片（或選取後按 Backspace / Delete）"
        @mousedown.prevent.stop
        @click.stop="handleDelete"
      >
        <Trash2 class="h-3.5 w-3.5" />
      </button>
    </div>
  </NodeViewWrapper>
</template>
