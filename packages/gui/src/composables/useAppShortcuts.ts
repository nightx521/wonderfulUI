// Windows-like app shortcuts for the desktop shell.
// Ctrl+W closes topmost UI then the window; Ctrl+Q quits; Ctrl+, settings;
// Ctrl+F search; F5 / Ctrl+R refresh library (not webview reload).

import { onMounted, onUnmounted } from 'vue';
import { usePlayerStore } from '../stores/player.ts';
import { useSettingsStore } from '../stores/settings.ts';
import { useUpdateStore } from '../stores/update.ts';
import { useShareStore } from '../stores/share.ts';
import { useAccountStore } from '../stores/account.ts';
import { useFilterStore } from '../stores/filter.ts';
import { useStorageStore } from '../stores/storage.ts';
import { useUiStore } from '../stores/ui.ts';
import {
  clickLayerCloseButton,
  matchAppShortcut,
  nextCloseableLayer,
} from '../utils/app-shortcuts.ts';
import { clientLog } from '../utils/client-log.ts';
import { SCAN_FAILURE_MESSAGE, scanCompletionFeedback } from '../utils/scan-feedback.ts';

function hasTauri(): boolean {
  return typeof window !== 'undefined' && !!window.__TAURI_INTERNALS__;
}

async function closeAppWindow(): Promise<void> {
  if (!hasTauri()) return;
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    await getCurrentWindow().close();
  } catch {
    /* ignore missing window API in tests */
  }
}

function focusSearchInput(): void {
  const storageSearch = document.querySelector<HTMLInputElement>('.storage-backdrop input.clip-search');
  const el = storageSearch ?? document.querySelector<HTMLInputElement>('input.search');
  if (!el) return;
  el.focus();
  el.select();
}

export function useAppShortcuts(): void {
  const player = usePlayerStore();
  const settings = useSettingsStore();
  const update = useUpdateStore();
  const share = useShareStore();
  const account = useAccountStore();
  const filter = useFilterStore();
  const storage = useStorageStore();
  const ui = useUiStore();

  function isShareOpen(): boolean {
    return share.status === 'starting' || share.status === 'running' || share.status === 'error';
  }

  function closeTopLayer(): boolean {
    const pairing = document.querySelector<HTMLButtonElement>('.mobile-pair-reject');
    if (pairing) {
      if (!pairing.disabled) pairing.click();
      return true;
    }
    const warning = document.querySelector<HTMLElement>('.record-warning-backdrop');
    if (warning) {
      warning.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
      return true;
    }
    if (update.modalOpen && (update.status === 'downloading' || update.status === 'installing')) return true;
    const noteOpen = !!storage.editing || !!storage.editingMatch || !!storage.unfavoriteMatchPrompt
      || document.querySelector('.video-note-backdrop') !== null;
    const storageOpen = !!storage.request || document.querySelector('.storage-backdrop') !== null;
    const layer = nextCloseableLayer({
      updateCloseable: update.modalOpen && (update.status === 'available' || update.status === 'error'),
      shareOpen: isShareOpen(),
      noteOpen,
      storageOpen,
      settingsOpen: settings.isOpen,
      playerOpen: player.isOpen,
      eventOpen: document.querySelector('.event-list-modal-backdrop') !== null,
    });
    if (!layer) return false;
    // Prefer the real close button so leave animations match a user click.
    if (clickLayerCloseButton(layer)) return true;
    // 备注保存中或视频管理批处理中关闭按钮禁用时，仅拦截 Ctrl+W，绝不穿透关闭底窗或退出应用
    if (layer === 'note' || layer === 'storage') {
      const selector = layer === 'note' ? 'button.video-note-close' : 'button.storage-manager-close';
      const btn = document.querySelector<HTMLButtonElement>(selector);
      if (btn?.disabled) return true;
      if (layer === 'note') {
        storage.editing = null;
        storage.editingMatch = null;
        storage.unfavoriteMatchPrompt = null;
      } else {
        storage.request = null;
      }
      return true;
    }
    // Fallbacks if the button is not mounted yet
    switch (layer) {
      case 'update':
        update.dismiss();
        break;
      case 'share':
        void share.stop();
        break;
      case 'settings':
        settings.setOpen(false);
        break;
      case 'player':
        player.requestClose();
        break;
      case 'event':
        document.querySelector<HTMLElement>('.event-list-modal-backdrop')?.click();
        break;
    }
    return true;
  }

  async function refreshLibrary(): Promise<void> {
    if (account.scraping || ui.scanOverlayVisible) return;
    const mode = filter.refreshScanMode;
    if (mode === 'full') ui.showScanOverlay();
    try {
      const result = await account.scrapeLibrary(mode);
      const feedback = scanCompletionFeedback(
        mode,
        result.totalErrors,
        result.accounts.filter(a => a.error && a.errorCode === 'partial_records').length,
      );
      ui.showToast(feedback.message, feedback.tone);
    } catch (e) {
      clientLog('error', 'library-scan', e instanceof Error ? e.message : String(e));
      ui.showToast(SCAN_FAILURE_MESSAGE, 'error');
    } finally {
      if (mode === 'full') ui.hideScanOverlay();
    }
  }

  function onKeydown(e: KeyboardEvent): void {
    const action = matchAppShortcut(e);
    if (!action) return;
    if (
      document.querySelector('.mobile-pair-backdrop')
      && action !== 'quit-window'
      && action !== 'close-layer-or-window'
    ) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    const overlayActive = !!storage.editing
      || !!storage.editingMatch
      || !!storage.unfavoriteMatchPrompt
      || !!storage.request
      || document.querySelector('.video-note-backdrop, .storage-backdrop') !== null;
    if (overlayActive && (action === 'open-settings' || action === 'refresh-library')) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    if (overlayActive && action === 'focus-search' && !document.querySelector('.storage-backdrop input.clip-search')) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }

    // Never steal F12 / browser-only combos; matchAppShortcut already ignores them.
    e.preventDefault();
    e.stopPropagation();

    switch (action) {
      case 'close-layer-or-window': {
        if (closeTopLayer()) return;
        void closeAppWindow();
        return;
      }
      case 'quit-window':
        void closeAppWindow();
        return;
      case 'open-settings':
        settings.setOpen(true);
        return;
      case 'focus-search':
        focusSearchInput();
        return;
      case 'refresh-library':
        void refreshLibrary();
        return;
    }
  }

  onMounted(() => {
    document.addEventListener('keydown', onKeydown, true);
  });
  onUnmounted(() => {
    document.removeEventListener('keydown', onKeydown, true);
  });
}
