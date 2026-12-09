// Non-secret persisted values kept as atomic files in the app's documents directory on native
// (avoiding the ~2 KB Keychain / EncryptedSharedPreferences value ceiling), and in localStorage
// on web. Pairing secrets remain in `kv.ts` (`expo-secure-store`).
//
// Backwards compatibility: values written by older builds live in `expo-secure-store` (`kv`).
// On first read, if the file is absent we read the legacy entry, atomically write the file, and
// delete the legacy entry only after the file commit succeeds.
import { sha256 } from '@noble/hashes/sha2.js';
import type { Directory as FsDirectory, File as FsFile } from 'expo-file-system';
import { Platform } from 'react-native';
import { hex, utf8 } from '../remote/bytes';
import { kv } from './kv';
import { persistedValue } from './persisted';

const DIR = 'kv';
const SAFE_KEY = /^[A-Za-z0-9._-]+$/;

type FsModule = typeof import('expo-file-system');
let fsPromise: Promise<FsModule> | null = null;
function loadFs(): Promise<FsModule> {
  return (fsPromise ??= import('expo-file-system'));
}

function fileName(key: string): string {
  if (SAFE_KEY.test(key) && !key.includes('..') && key.length <= 96) return `${key}.json`;
  const prefix = key.replace(/[^A-Za-z0-9._-]/g, '_').slice(0, 48);
  const digest = hex(sha256(utf8(key))).slice(0, 16);
  return `${prefix}.${digest}.json`;
}

function kvDir(fs: FsModule): FsDirectory {
  const dir = new fs.Directory(fs.Paths.document, DIR);
  if (!dir.exists) dir.create({ intermediates: true, idempotent: true });
  return dir;
}

async function readFileText(file: FsFile): Promise<string> {
  if (typeof file.text === 'function') return file.text();
  return file.textSync();
}

async function writeAtomic(fs: FsModule, dir: FsDirectory, name: string, value: string): Promise<void> {
  const target = new fs.File(dir, name);
  const tmpName = `${name}.${Date.now().toString(36)}.${Math.random().toString(36).slice(2, 8)}.tmp`;
  const tmp = new fs.File(dir, tmpName);
  try {
    if (!tmp.exists) tmp.create({ overwrite: true });
    if (typeof tmp.write === 'function') await tmp.write(value);
    else tmp.writeSync(value);
    if (typeof tmp.move === 'function') await tmp.move(target, { overwrite: true });
    else if (typeof tmp.moveSync === 'function') tmp.moveSync(target, { overwrite: true });
    else {
      // Minimal test mocks without move/moveSync fall back to direct target write.
      if (!target.exists) target.create({ overwrite: true });
      target.writeSync(value);
      if (tmp.exists) tmp.delete();
    }
  } catch (error) {
    try {
      if (tmp.exists) tmp.delete();
    } catch {
      // Best-effort temp cleanup.
    }
    throw error;
  }
}

export const fileKv =
  Platform.OS === 'web'
    ? kv
    : {
        async get(key: string): Promise<string | null> {
          const fs = await loadFs();
          const dir = kvDir(fs);
          const name = fileName(key);
          const target = new fs.File(dir, name);
          if (target.exists) return readFileText(target);
          const legacy = await kv.get(key);
          if (legacy === null) return null;
          try {
            await writeAtomic(fs, dir, name, legacy);
            await kv.del(key).catch(() => undefined);
          } catch {
            // Keep the legacy copy intact if migration write fails; retry on next read.
          }
          return legacy;
        },
        async set(key: string, value: string): Promise<void> {
          const fs = await loadFs();
          const dir = kvDir(fs);
          await writeAtomic(fs, dir, fileName(key), value);
          await kv.del(key).catch(() => undefined);
        },
        async del(key: string): Promise<void> {
          const fs = await loadFs();
          const dir = kvDir(fs);
          const target = new fs.File(dir, fileName(key));
          if (target.exists) target.delete();
          await kv.del(key).catch(() => undefined);
        },
      };

/** A non-secret persisted value stored in `fileKv` with lazy migration from legacy `kv`. */
export function persistedFile<T extends object>(key: string, initial: T, options?: { replaceable?: boolean }) {
  return persistedValue(fileKv, key, initial, options);
}

/** Optional non-secret preferences stored in `fileKv`; callers need not handle save errors. */
export function rememberedFile<T extends object>(key: string, initial: T) {
  const store = persistedValue(fileKv, key, initial);
  return {
    ready: store.ready.catch(() => undefined),
    get: store.get,
    subscribe: store.subscribe,
    set(patch: Partial<T> | ((v: T) => T)) {
      void store.set(patch).catch(() => undefined);
    },
  };
}
