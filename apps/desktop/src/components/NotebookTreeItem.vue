<script setup lang="ts">
import { ref } from 'vue';
import type { NotebookTreeNode } from '@/stores/notes';
import {
  ChevronDown,
  ChevronRight,
  Folder,
  FolderPlus,
  Pencil,
  Sparkles,
  Trash2,
} from 'lucide-vue-next';

const props = defineProps<{
  node: NotebookTreeNode;
  depth: number;
  selectedId: string | null;
}>();

const emit = defineEmits<{
  select: [id: string];
  createChild: [parentId: string];
  rename: [id: string, currentName: string];
  remove: [id: string, name: string];
  shareAi: [id: string, name: string];
}>();

const expanded = ref(true);
</script>

<template>
  <div>
    <div
      class="group flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-[13px] cursor-pointer transition"
      :style="{ paddingLeft: `${8 + depth * 14}px` }"
      :class="
        selectedId === node.notebook.id
          ? 'bg-[var(--surface-active)] text-[var(--ink-primary)] font-medium'
          : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
      "
      @click="emit('select', node.notebook.id)"
    >
      <button
        type="button"
        class="flex h-4 w-4 shrink-0 items-center justify-center rounded text-[var(--ink-muted)] hover:text-[var(--ink-primary)] cursor-pointer"
        :class="{ 'opacity-0 pointer-events-none': node.children.length === 0 }"
        title="展開／收合子筆記本"
        @click.stop="expanded = !expanded"
      >
        <ChevronDown v-if="expanded" class="h-3.5 w-3.5" />
        <ChevronRight v-else class="h-3.5 w-3.5" />
      </button>

      <Folder
        class="h-4 w-4 shrink-0 transition"
        :class="selectedId === node.notebook.id ? 'text-[var(--accent)]' : 'text-[var(--ink-muted)]'"
      />
      <span class="flex-1 truncate">{{ node.notebook.name }}</span>

      <span class="text-[11px] text-[var(--ink-muted)] tabular-nums shrink-0 group-hover:hidden">
        {{ node.notebook.noteCount ?? 0 }}
      </span>

      <div class="hidden group-hover:flex items-center gap-0.5 shrink-0">
        <button
          type="button"
          class="rounded p-0.5 text-[var(--ink-muted)] hover:text-[var(--accent)] cursor-pointer"
          title="給 AI 閱讀此筆記本"
          @click.stop="emit('shareAi', node.notebook.id, node.notebook.name)"
        >
          <Sparkles class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          class="rounded p-0.5 text-[var(--ink-muted)] hover:text-[var(--accent)] cursor-pointer"
          title="新增子筆記本"
          @click.stop="emit('createChild', node.notebook.id)"
        >
          <FolderPlus class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          class="rounded p-0.5 text-[var(--ink-muted)] hover:text-[var(--accent)] cursor-pointer"
          title="重新命名"
          @click.stop="emit('rename', node.notebook.id, node.notebook.name)"
        >
          <Pencil class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          class="rounded p-0.5 text-[var(--ink-muted)] hover:text-rose-500 cursor-pointer"
          title="刪除筆記本"
          @click.stop="emit('remove', node.notebook.id, node.notebook.name)"
        >
          <Trash2 class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>

    <div v-if="expanded && node.children.length > 0">
      <NotebookTreeItem
        v-for="child in node.children"
        :key="child.notebook.id"
        :node="child"
        :depth="depth + 1"
        :selected-id="selectedId"
        @select="emit('select', $event)"
        @create-child="emit('createChild', $event)"
        @rename="(id, name) => emit('rename', id, name)"
        @remove="(id, name) => emit('remove', id, name)"
        @share-ai="(id, name) => emit('shareAi', id, name)"
      />
    </div>
  </div>
</template>
