<script setup lang="ts">
import { ref } from 'vue';
import type { NotebookTreeNode } from '@/stores/notes';
import {
  ChevronDown,
  ChevronRight,
  Folder,
  FolderPlus,
  Pencil,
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
}>();

const expanded = ref(true);
</script>

<template>
  <div>
    <div
      class="group flex items-center gap-1 rounded-lg px-2 py-1.5 text-sm cursor-pointer transition"
      :style="{ paddingLeft: `${8 + depth * 14}px` }"
      :class="
        selectedId === node.notebook.id
          ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 font-medium'
          : 'text-neutral-700 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800/70'
      "
      @click="emit('select', node.notebook.id)"
    >
      <button
        type="button"
        class="flex h-4 w-4 shrink-0 items-center justify-center rounded text-neutral-400 hover:text-neutral-700 dark:hover:text-neutral-200"
        :class="{ 'opacity-0 pointer-events-none': node.children.length === 0 }"
        title="展開／收合子筆記本"
        @click.stop="expanded = !expanded"
      >
        <ChevronDown v-if="expanded" class="h-3.5 w-3.5" />
        <ChevronRight v-else class="h-3.5 w-3.5" />
      </button>

      <Folder class="h-4 w-4 shrink-0 text-indigo-500/80" />
      <span class="flex-1 truncate">{{ node.notebook.name }}</span>

      <span class="text-[11px] text-neutral-400 tabular-nums shrink-0 group-hover:hidden">
        {{ node.notebook.noteCount ?? 0 }}
      </span>

      <div class="hidden group-hover:flex items-center gap-0.5 shrink-0">
        <button
          type="button"
          class="rounded p-0.5 text-neutral-400 hover:text-indigo-600 dark:hover:text-indigo-400"
          title="新增子筆記本"
          @click.stop="emit('createChild', node.notebook.id)"
        >
          <FolderPlus class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          class="rounded p-0.5 text-neutral-400 hover:text-indigo-600 dark:hover:text-indigo-400"
          title="重新命名"
          @click.stop="emit('rename', node.notebook.id, node.notebook.name)"
        >
          <Pencil class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          class="rounded p-0.5 text-neutral-400 hover:text-rose-600 dark:hover:text-rose-400"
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
      />
    </div>
  </div>
</template>
