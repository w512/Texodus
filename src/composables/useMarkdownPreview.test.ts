import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { EditorState } from '@codemirror/state';
import type { EditorView } from '@codemirror/view';
import { useSettingsStore } from '../stores/settings';
import { bracketedAnchors, interpolateAnchors, useMarkdownPreview, type ScrollAnchor } from './useMarkdownPreview';

type ScrollMeasure = {
  read: (view: EditorView) => number;
  write?: (top: number, view: EditorView) => void;
};


describe('markdown preview scroll anchors', () => {
  it('interpolates in both directions and clamps outside the range', () => {
    const anchors: ScrollAnchor[] = [
      { line: 0, top: 0 },
      { line: 10, top: 100 },
      { line: 20, top: 300 },
    ];

    expect(interpolateAnchors(anchors, 'line', 5, 'top')).toBe(50);
    expect(interpolateAnchors(anchors, 'top', 200, 'line')).toBe(15);
    expect(interpolateAnchors(anchors, 'line', -1, 'top')).toBe(0);
    expect(interpolateAnchors(anchors, 'line', 30, 'top')).toBe(300);
  });

  it('adds virtual document-edge anchors around preview blocks', () => {
    const container = document.createElement('div');
    Object.defineProperties(container, {
      scrollHeight: { value: 500 },
      clientHeight: { value: 100 },
    });
    const block = document.createElement('p');
    block.dataset.sourceLine = '4';
    Object.defineProperty(block, 'offsetTop', { value: 80 });
    container.appendChild(block);

    expect(bracketedAnchors(container, 20)).toEqual([
      { line: 0, top: 0 },
      { line: 4, top: 80 },
      { line: 20, top: 400 },
    ]);
  });

  it('still provides an interpolation range for an empty preview', () => {
    const container = document.createElement('div');
    Object.defineProperties(container, {
      scrollHeight: { value: 100 },
      clientHeight: { value: 100 },
    });

    expect(bracketedAnchors(container, 1)).toEqual([
      { line: 0, top: 0 },
      { line: 1, top: 0 },
    ]);
  });
});

// Layout restoration needs measurements from after the panes have reflowed;
// jsdom has no layout, so model different editor and preview line heights.
describe('scroll position across layout changes', () => {
  let lineHeight: number;
  let previewStep: number;
  let editorPadding: number;
  let view: EditorView;
  let preview: HTMLElement;
  let measures: ScrollMeasure[];
  let frames: FrameRequestCallback[];
  const sync = useMarkdownPreview();

  beforeEach(() => {
    setActivePinia(createPinia());
    frames = [];
    vi.stubGlobal('requestAnimationFrame', vi.fn((callback: FrameRequestCallback) => {
      frames.push(callback);
      return frames.length;
    }));
    vi.stubGlobal('cancelAnimationFrame', vi.fn());
    lineHeight = 20;
    editorPadding = 0;
    previewStep = 400;
    measures = [];
    const state = EditorState.create({ doc: Array.from({ length: 21 }, () => 'text').join('\n') });
    const scrollDOM = document.createElement('div');
    Object.defineProperty(scrollDOM, 'clientHeight', { value: 200, configurable: true });
    const blockAtLine = (index: number) => ({
      from: state.doc.line(index + 1).from,
      top: index * lineHeight,
      height: lineHeight,
    });
    view = {
      state,
      scrollDOM,
      dispatch: vi.fn(),
      get documentTop() { return editorPadding - scrollDOM.scrollTop; },
      lineBlockAtHeight: (top: number) => blockAtLine(Math.min(20, Math.floor(top / lineHeight))),
      lineBlockAt: (pos: number) => blockAtLine(state.doc.lineAt(pos).number - 1),
      requestMeasure: (request: ScrollMeasure) => measures.push(request),
    } as unknown as EditorView;
    preview = document.createElement('div');
    Object.defineProperties(preview, {
      clientHeight: { value: 200, configurable: true },
      scrollHeight: { get: () => previewStep * 2 + 200 },
    });
    for (const line of [0, 10, 20]) {
      const block = document.createElement('p');
      block.dataset.sourceLine = String(line);
      Object.defineProperty(block, 'offsetTop', { get: () => line / 10 * previewStep });
      preview.appendChild(block);
    }
    sync.setEditorView(view);
    sync.setPreviewElement(preview);
  });

  afterEach(() => {
    sync.setEditorView(null);
    sync.setPreviewElement(null);
    vi.unstubAllGlobals();
  });

  function measure() {
    for (const frame of frames.splice(0)) frame(0);
    for (const request of measures.splice(0)) request.write?.(request.read(view), view);
  }

  it('maps preview to the same fractional source line after editor rewrapping', () => {
    preview.scrollTop = 420; // source line 10.5
    const line = sync.captureScrollPosition('preview')!;
    sync.restoreScrollPosition(line, 'focus');
    expect(view.scrollDOM.scrollTop).toBe(0);

    // CodeMirror updates its height map before executing the measurement.
    lineHeight = 60;
    measure();
    expect(view.scrollDOM.scrollTop).toBe(630);
  });

  it('maps editor to preview using the new preview geometry', () => {
    view.scrollDOM.scrollTop = 210; // source line 10.5
    const line = sync.captureScrollPosition('focus')!;
    previewStep = 600;
    sync.restoreScrollPosition(line, 'preview');
    expect(preview.scrollTop).toBe(630);
    expect(measures).toHaveLength(0); // the hidden editor must not be measured
  });

  it('restores both panes on entering split view without an old sync taking over', () => {
    view.scrollDOM.scrollTop = 210;
    sync.syncFromEditor();
    const line = sync.captureScrollPosition('focus')!;
    expect(cancelAnimationFrame).toHaveBeenCalledWith(1);

    lineHeight = 40;
    previewStep = 600;
    sync.restoreScrollPosition(line, 'split');
    sync.syncFromPreview();
    measure();
    expect(view.scrollDOM.scrollTop).toBe(420);
    expect(preview.scrollTop).toBe(630);
  });

  it('ignores a queued restoration superseded by another mode switch', () => {
    preview.scrollTop = 420;
    sync.restoreScrollPosition(sync.captureScrollPosition('preview')!, 'focus');
    preview.scrollTop = 160;
    sync.restoreScrollPosition(sync.captureScrollPosition('preview')!, 'split');
    measure();
    expect(view.scrollDOM.scrollTop).toBe(80);
    expect(preview.scrollTop).toBe(160);
  });

  it('accounts for editor padding in both directions', () => {
    editorPadding = 32;
    view.scrollDOM.scrollTop = 242;
    const line = sync.captureScrollPosition('focus')!;
    expect(line).toBe(10.5);
    sync.restoreScrollPosition(line, 'focus');
    lineHeight = 40;
    measure();
    expect(view.scrollDOM.scrollTop).toBe(452);
  });

  it('exposes only visible panes to search and formatting', () => {
    useSettingsStore().layoutMode = 'preview';
    expect(sync.getEditorView()).toBeNull();
    expect(sync.getPreviewElement()).toBe(preview);
    useSettingsStore().layoutMode = 'focus';
    expect(sync.getEditorView()).toBe(view);
    expect(sync.getPreviewElement()).toBeNull();
    useSettingsStore().layoutMode = 'split';
    expect(sync.getEditorView()).toBe(view);
    expect(sync.getPreviewElement()).toBe(preview);
  });

  it('does not sync scrolling to or from a hidden pane', () => {
    useSettingsStore().layoutMode = 'preview';
    sync.syncFromPreview();
    useSettingsStore().layoutMode = 'focus';
    sync.syncFromEditor();
    expect(requestAnimationFrame).not.toHaveBeenCalled();
  });
});
