import { defineStore } from 'pinia';
import { shallowRef, ref } from 'vue';
import type { StorageTab } from '../utils/storage.ts';

export interface StorageRequest {
  tab: StorageTab;
  scope?: string[];
  kinds?: string[];
  path?: string;
  intent?: 'trash' | 'star';
  wholeMatch?: boolean;
}

export const useStorageStore = defineStore('storage', () => {
  const request = shallowRef<StorageRequest | null>(null);
  const showCleared = ref(false);
  function open(value: StorageRequest) { request.value = value; }
  return { request, open, showCleared };
});
