<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { basicSetup, EditorView } from 'codemirror';
import { Compartment, EditorState, RangeSetBuilder, StateEffect, StateField } from '@codemirror/state';
import { Decoration, type DecorationSet } from '@codemirror/view';
import { markdown } from '@codemirror/lang-markdown';
import { html } from '@codemirror/lang-html';
import { oneDark } from '@codemirror/theme-one-dark';
import { pastedFiles } from '@/utils/clipboard';
import { findTextMatches, type TextMatchRange } from '@/utils/editorTools';

interface SearchSpec {
  query: string;
  caseSensitive: boolean;
  activeIndex: number;
}

interface SearchFieldState {
  spec: SearchSpec;
  matches: TextMatchRange[];
  decorations: DecorationSet;
}

const setSearchEffect = StateEffect.define<SearchSpec>();

const baseMatchDeco = Decoration.mark({ class: 'cm-mynote-find-match' });
const activeMatchDeco = Decoration.mark({
  class: 'cm-mynote-find-match cm-mynote-find-match-active',
});

function computeSearchFieldState(
  docText: string,
  spec: SearchSpec,
): SearchFieldState {
  const matches = findTextMatches(docText, spec.query, spec.caseSensitive);
  const activeIndex =
    matches.length > 0
      ? ((spec.activeIndex % matches.length) + matches.length) % matches.length
      : 0;
  const builder = new RangeSetBuilder<Decoration>();
  for (let i = 0; i < matches.length; i += 1) {
    const m = matches[i];
    builder.add(m.from, m.to, i === activeIndex ? activeMatchDeco : baseMatchDeco);
  }
  return {
    spec: { ...spec, activeIndex },
    matches,
    decorations: builder.finish(),
  };
}

const searchField = StateField.define<SearchFieldState>({
  create() {
    return {
      spec: { query: '', caseSensitive: false, activeIndex: 0 },
      matches: [],
      decorations: Decoration.none,
    };
  },
  update(value, tr) {
    let nextSpec: SearchSpec | null = null;
    for (const effect of tr.effects) {
      if (effect.is(setSearchEffect)) {
        nextSpec = effect.value;
      }
    }
    if (!nextSpec && !tr.docChanged) {
      return value;
    }
    const specToApply = nextSpec ?? value.spec;
    if (!specToApply.query) {
      if (!value.spec.query && !nextSpec) return value;
      return {
        spec: { query: '', caseSensitive: specToApply.caseSensitive, activeIndex: 0 },
        matches: [],
        decorations: Decoration.none,
      };
    }
    return computeSearchFieldState(tr.state.doc.toString(), specToApply);
  },
  provide: (f) => EditorView.decorations.from(f, (s) => s.decorations),
});

const props = defineProps<{
  modelValue: string;
  language: 'markdown' | 'html';
  dark: boolean;
  readOnly?: boolean;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: string];
  searchStats: [total: number, activeIndex: number];
  attachFiles: [files: File[] | Promise<File[]>];
}>();

const containerEl = ref<HTMLDivElement | null>(null);
let view: EditorView | null = null;
const langCompartment = new Compartment();
const themeCompartment = new Compartment();
const readOnlyCompartment = new Compartment();
let suppressingUpdate = false;

const baseTheme = EditorView.theme({
  '&': {
    height: '100%',
    fontSize: '14px',
    backgroundColor: 'var(--surface-editor)',
    color: 'var(--ink-primary)',
  },
  '.cm-gutters': {
    backgroundColor: 'var(--surface-editor)',
    borderRight: '1px solid var(--border-subtle)',
    color: 'var(--ink-muted)',
  },
  '.cm-scroller': {
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace',
    lineHeight: '1.7',
    padding: '20px 28px',
  },
  '&.cm-focused': {
    outline: 'none',
  },
});

function getLangExtension(lang: 'markdown' | 'html') {
  return lang === 'markdown' ? markdown() : html();
}

onMounted(() => {
  if (!containerEl.value) return;

  const state = EditorState.create({
    doc: props.modelValue,
    extensions: [
      basicSetup,
      EditorView.lineWrapping,
      baseTheme,
      langCompartment.of(getLangExtension(props.language)),
      themeCompartment.of(props.dark ? oneDark : []),
      readOnlyCompartment.of(EditorState.readOnly.of(Boolean(props.readOnly))),
      searchField,
      EditorView.domEventHandlers({
        paste(event) {
          if (props.readOnly) return false;
          const files = pastedFiles(event.clipboardData);
          if (!files) return false;
          event.preventDefault();
          emit('attachFiles', files);
          return true;
        },
        drop(event) {
          if (props.readOnly) return false;
          const files = Array.from(event.dataTransfer?.files ?? []);
          if (files.length === 0) return false;
          event.preventDefault();
          emit('attachFiles', files);
          return true;
        },
      }),
      EditorView.updateListener.of((update) => {
        if (update.docChanged) {
          if (!suppressingUpdate) {
            emit('update:modelValue', update.state.doc.toString());
          }
          const st = update.state.field(searchField, false);
          if (st && st.spec.query) {
            emit('searchStats', st.matches.length, st.spec.activeIndex);
          }
        }
      }),
    ],
  });

  view = new EditorView({
    state,
    parent: containerEl.value,
  });
});

watch(
  () => props.modelValue,
  (nextDoc) => {
    if (!view) return;
    const current = view.state.doc.toString();
    if (current === nextDoc) return;
    suppressingUpdate = true;
    view.dispatch({
      changes: { from: 0, to: current.length, insert: nextDoc },
    });
    suppressingUpdate = false;
  },
);

watch(
  () => props.language,
  (lang) => {
    view?.dispatch({
      effects: langCompartment.reconfigure(getLangExtension(lang)),
    });
  },
);

watch(
  () => props.dark,
  (isDark) => {
    view?.dispatch({
      effects: themeCompartment.reconfigure(isDark ? oneDark : []),
    });
  },
);

watch(
  () => props.readOnly,
  (ro) => {
    view?.dispatch({
      effects: readOnlyCompartment.reconfigure(EditorState.readOnly.of(Boolean(ro))),
    });
  },
);

function getSearchResult(): { total: number; activeIndex: number } {
  if (!view) return { total: 0, activeIndex: 0 };
  const st = view.state.field(searchField, false);
  return {
    total: st?.matches.length ?? 0,
    activeIndex: st?.spec.activeIndex ?? 0,
  };
}

function setSearch(
  query: string,
  caseSensitive: boolean,
  activeIndex = 0,
): { total: number; activeIndex: number } {
  if (!view) return { total: 0, activeIndex: 0 };
  view.dispatch({
    effects: setSearchEffect.of({ query, caseSensitive, activeIndex }),
  });
  const st = view.state.field(searchField, false);
  const active = st?.matches[st.spec.activeIndex];
  if (active) {
    view.dispatch({
      effects: EditorView.scrollIntoView(active.from, { y: 'center' }),
    });
  }
  return getSearchResult();
}

function stepSearch(delta: 1 | -1): { total: number; activeIndex: number } {
  if (!view) return { total: 0, activeIndex: 0 };
  const st = view.state.field(searchField, false);
  if (!st || st.matches.length === 0) {
    return { total: 0, activeIndex: 0 };
  }
  return setSearch(
    st.spec.query,
    st.spec.caseSensitive,
    st.spec.activeIndex + delta,
  );
}

function replaceCurrent(
  replacement: string,
): { total: number; activeIndex: number; replaced: number } {
  if (!view || props.readOnly) {
    return { ...getSearchResult(), replaced: 0 };
  }
  const st = view.state.field(searchField, false);
  if (!st || st.matches.length === 0) {
    return { total: 0, activeIndex: 0, replaced: 0 };
  }
  const current = st.matches[st.spec.activeIndex];
  if (!current) {
    return { ...getSearchResult(), replaced: 0 };
  }
  view.dispatch({
    changes: { from: current.from, to: current.to, insert: replacement },
  });
  const updated = view.state.field(searchField, false);
  const nextActive = updated?.matches[updated.spec.activeIndex];
  if (nextActive) {
    view.dispatch({
      effects: EditorView.scrollIntoView(nextActive.from, { y: 'center' }),
    });
  }
  return { ...getSearchResult(), replaced: 1 };
}

function replaceAll(
  replacement: string,
): { total: number; activeIndex: number; replaced: number } {
  if (!view || props.readOnly) {
    return { ...getSearchResult(), replaced: 0 };
  }
  const st = view.state.field(searchField, false);
  if (!st || st.matches.length === 0) {
    return { total: 0, activeIndex: 0, replaced: 0 };
  }
  const count = st.matches.length;
  view.dispatch({
    changes: st.matches.map((m) => ({
      from: m.from,
      to: m.to,
      insert: replacement,
    })),
  });
  return { ...getSearchResult(), replaced: count };
}

function scrollToLine(lineNumber: number) {
  if (!view) return;
  const clamped = Math.max(1, Math.min(view.state.doc.lines, lineNumber));
  const line = view.state.doc.line(clamped);
  view.dispatch({
    selection: { anchor: line.from },
    effects: EditorView.scrollIntoView(line.from, { y: 'start', yMargin: 24 }),
  });
}

function insertText(text: string) {
  if (!view || props.readOnly) return;
  view.dispatch(view.state.replaceSelection(text), { userEvent: 'input.paste' });
}

defineExpose({
  insertText,
  setSearch,
  stepSearch,
  replaceCurrent,
  replaceAll,
  scrollToLine,
});

onBeforeUnmount(() => {
  view?.destroy();
  view = null;
});
</script>

<template>
  <div ref="containerEl" class="h-full w-full overflow-hidden" />
</template>
