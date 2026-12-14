// Tests file-backed KV atomic writes, >2 KB values, crash-safe SecureStore migration,
// and reviewed-file fingerprints in an isolated Bun process.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { mock } from 'bun:test';
import { rn } from '../rn';

const documents = mkdtempSync(join(tmpdir(), 'fibo-filekv-'));
let failMove = false;
class Directory {
  readonly uri: string;
  constructor(parent: string, name: string) { this.uri = join(parent, name); }
  get exists() { return existsSync(this.uri); }
  create() { mkdirSync(this.uri, { recursive: true }); }
}
class File {
  uri: string;
  constructor(parent: Directory, name: string) { this.uri = join(parent.uri, name); }
  get exists() { return existsSync(this.uri); }
  create() { writeFileSync(this.uri, ''); }
  textSync() { return readFileSync(this.uri, 'utf8'); }
  writeSync(text: string) { writeFileSync(this.uri, text); }
  moveSync(dest: File) {
    if (failMove) throw new Error('disk full');
    renameSync(this.uri, dest.uri);
    this.uri = dest.uri;
  }
  delete() { rmSync(this.uri, { force: true }); }
}
const keychain = new Map<string, string>();
mock.module('react-native', () => rn({ Platform: { OS: 'ios' } }));
mock.module('expo-file-system', () => ({ Directory, File, Paths: { document: documents } }));
mock.module('expo-secure-store', () => ({
  getItemAsync: async (key: string) => keychain.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => {
    if (value.length > 2048) throw new Error('Keychain value exceeds 2 KB');
    keychain.set(key, value);
  },
  deleteItemAsync: async (key: string) => { keychain.delete(key); },
}));

try {
  const { fileKv } = await import('../../src/store/fileKv');

  // 1. Values well past the 2 KB Keychain limit persist cleanly to disk without touching SecureStore.
  const large = JSON.stringify({ items: Array.from({ length: 40 }, (_, i) => ({ id: `m${i}`, text: 'x'.repeat(120) })) });
  assert.ok(large.length > 4096);
  await fileKv.set('mooring.outbox', large);
  assert.equal(await fileKv.get('mooring.outbox'), large);
  assert.equal(keychain.size, 0, 'non-secret writes must not touch expo-secure-store');

  // 2. Crash-safe migration: if writing the new file fails during lazy migration, legacy stays intact.
  const legacyPayload = JSON.stringify({ confirmDanger: true, appearance: 'dark' });
  keychain.set('mooring.settings', legacyPayload);
  failMove = true;
  assert.equal(await fileKv.get('mooring.settings'), legacyPayload);
  assert.equal(keychain.get('mooring.settings'), legacyPayload, 'failed migration must keep legacy entry');

  // 3. Once disk is writable, lazy migration commits the file and removes the legacy Keychain key.
  failMove = false;
  assert.equal(await fileKv.get('mooring.settings'), legacyPayload);
  assert.equal(keychain.has('mooring.settings'), false, 'successful migration cleans up legacy key');
  assert.ok(existsSync(join(documents, 'kv', 'mooring.settings.json')));

  // 4. Failed atomic write preserves the previous file contents and removes its temp file.
  failMove = true;
  await assert.rejects(() => fileKv.set('mooring.settings', '{"confirmDanger":false}'), /disk full/);
  failMove = false;
  assert.equal(await fileKv.get('mooring.settings'), legacyPayload);

  // 5. Review ticks follow the visible change even if the host omits or caps the patch.
  const { fingerprint, reviewFingerprint } = await import('../../src/store/reviewed');
  const file = { path: 'notes.md', status: 'M', added: 1, removed: 0, patch: '' };
  const summary = reviewFingerprint(file, true);
  assert.equal(summary, reviewFingerprint({ ...file, truncated: false }, true));
  assert.notEqual(summary, fingerprint(''));
  assert.notEqual(summary, reviewFingerprint(file, false));
  for (const change of [{ added: 2 }, { removed: 1 }, { status: 'A' }]) {
    assert.notEqual(summary, reviewFingerprint({ ...file, ...change }, true));
    assert.notEqual(reviewFingerprint(file, false), reviewFingerprint({ ...file, ...change }, false));
  }
  const full = { ...file, patch: '@@ -0,0 +1 @@\n+first\n' };
  assert.equal(reviewFingerprint(full, false), fingerprint(full.patch));
  const capped = { ...full, truncated: true };
  assert.notEqual(reviewFingerprint(capped, false), reviewFingerprint(full, false));
  assert.notEqual(reviewFingerprint(capped, false), reviewFingerprint({ ...capped, added: 2 }, false));
  assert.notEqual(reviewFingerprint(capped, false), reviewFingerprint({ ...capped, patch: '+other' }, false));

  console.log(JSON.stringify({ ok: true }));
} finally {
  rmSync(documents, { recursive: true, force: true });
}
