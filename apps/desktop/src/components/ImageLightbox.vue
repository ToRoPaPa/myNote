<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { X, ZoomIn, ZoomOut } from 'lucide-vue-next';

const props = defineProps<{
  src: string | null;
  alt?: string;
}>();

const emit = defineEmits<{
  close: [];
}>();

const actualSize = ref(false);

function handleKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape' && props.src) {
    emit('close');
  }
}

onMounted(() => window.addEventListener('keydown', handleKeydown));
onBeforeUnmount(() => window.removeEventListener('keydown', handleKeydown));
</script>

<template>
  <Teleport to="body">
    <div
      v-if="src"
      class="fixed inset-0 z-50 flex flex-col bg-black/85 backdrop-blur-xs"
      @click.self="emit('close')"
    >
      <header class="flex items-center justify-between px-5 py-3 text-white/90">
        <span class="truncate text-xs font-medium">{{ alt || '圖片預覽' }}</span>
        <div class="flex items-center gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1 rounded-lg bg-white/10 hover:bg-white/20 px-2.5 py-1.5 text-xs transition cursor-pointer"
            @click="actualSize = !actualSize"
          >
            <ZoomOut v-if="actualSize" class="h-3.5 w-3.5" />
            <ZoomIn v-else class="h-3.5 w-3.5" />
            <span>{{ actualSize ? '符合視窗' : '原始尺寸' }}</span>
          </button>
          <button
            type="button"
            class="rounded-lg bg-white/10 hover:bg-white/20 p-1.5 transition cursor-pointer"
            title="關閉 (Esc)"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </button>
        </div>
      </header>

      <div
        class="flex-1 min-h-0 overflow-auto flex items-center justify-center p-6"
        @click.self="emit('close')"
      >
        <img
          :src="src"
          :alt="alt ?? ''"
          class="rounded-lg shadow-2xl transition-all"
          :class="
            actualSize
              ? 'max-w-none max-h-none'
              : 'max-w-full max-h-full object-contain'
          "
        />
      </div>
    </div>
  </Teleport>
</template>
