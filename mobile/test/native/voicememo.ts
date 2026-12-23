// Isolated hook test for useVoiceMemo unmount cancellation and recorder teardown.
import assert from 'node:assert/strict';
import { mock } from 'bun:test';
import { rn } from '../rn';

// Minimal deterministic React hooks harness supporting useState, useRef and useEffect teardown.
type Cleanup = () => void;
let hookCursor = 0;
const slots: unknown[] = [];
const cleanups: (Cleanup | undefined)[] = [];
const stateWrites: string[] = [];
let unmounted = false;

function resetHarness() {
  hookCursor = 0;
  slots.length = 0;
  cleanups.length = 0;
  stateWrites.length = 0;
  unmounted = false;
}

function unmountAll() {
  unmounted = true;
  for (const fn of cleanups) fn?.();
  cleanups.length = 0;
}

const React = await import('react');
mock.module('react', () => ({
  ...React,
  useRef<T>(initial: T) {
    const i = hookCursor++;
    if (!(i in slots)) slots[i] = { current: initial };
    return slots[i] as { current: T };
  },
  useState<T>(initial: T | (() => T)) {
    const i = hookCursor++;
    if (!(i in slots)) slots[i] = typeof initial === 'function' ? (initial as () => T)() : initial;
    const set = (next: T | ((prev: T) => T)) => {
      stateWrites.push(`${i}:${unmounted ? 'after-unmount' : 'mounted'}`);
      slots[i] = typeof next === 'function' ? (next as (prev: T) => T)(slots[i] as T) : next;
    };
    return [slots[i] as T, set] as const;
  },
  useEffect(effect: () => void | Cleanup) {
    const i = hookCursor++;
    if (!(i in slots)) {
      slots[i] = true;
      const cleanup = effect();
      if (typeof cleanup === 'function') cleanups.push(cleanup);
    }
  },
}));

mock.module('react-native', () => rn({ Platform: { OS: 'ios' } }));

let permissionGate = Promise.withResolvers<{ granted: boolean }>();
let prepareGate = Promise.withResolvers<void>();
let stopShouldThrowSync = false;
const recorder = {
  uri: 'file:///voice.m4a',
  isRecording: false,
  // As Android's recorder has it: prepared from the call on, until stop gives it back.
  prepared: false,
  recordCalls: 0,
  stopCalls: 0,
  async prepareToRecordAsync() {
    if (this.prepared) throw new Error('AudioRecorderAlreadyPreparedException');
    this.prepared = true;
    await prepareGate.promise;
  },
  record() {
    this.recordCalls++;
    this.isRecording = true;
  },
  async stop() {
    this.stopCalls++;
    this.isRecording = false;
    this.prepared = false;
    if (stopShouldThrowSync) throw new Error('recorder already disposed');
  },
  getStatus() {
    return { metering: -20 };
  },
};

mock.module('expo-audio', () => ({
  AudioQuality: { MEDIUM: 1 },
  IOSOutputFormat: { MPEG4AAC: 'aac' },
  requestRecordingPermissionsAsync: () => permissionGate.promise,
  setAudioModeAsync: async () => undefined,
  useAudioRecorder: () => recorder,
}));

class MockFile {
  constructor(readonly uri: string) {}
  size = 100;
  async base64() { return 'AAAA'; }
  async bytes() { return new Uint8Array(0); }
  delete() {}
}
mock.module('expo-file-system', () => ({ File: MockFile }));

const { useVoiceMemo } = await import('../../src/ui/voicememo');

// Case 1: unmount while actively recording stops recorder and ignores late transcribe completion.
{
  resetHarness();
  recorder.isRecording = false;
  recorder.recordCalls = 0;
  recorder.stopCalls = 0;
  stopShouldThrowSync = false;
  permissionGate = Promise.withResolvers();
  prepareGate = Promise.withResolvers();
  const transcribeGate = Promise.withResolvers<string>();
  const texts: string[] = [];
  const errors: string[] = [];

  const memo = useVoiceMemo(
    () => transcribeGate.promise,
    (said) => texts.push(said),
    (why) => errors.push(why),
  );
  const starting = memo.start();
  permissionGate.resolve({ granted: true });
  prepareGate.resolve();
  await starting;
  assert.equal(recorder.recordCalls, 1);
  assert.equal(recorder.isRecording, true);

  // Unmount mid-recording: must stop recorder immediately and bump turn.
  unmountAll();
  assert.equal(recorder.stopCalls, 1, 'unmount stops active recorder');
  assert.equal(recorder.isRecording, false);

  // Late transcribe resolution must not trigger callbacks or state writes.
  transcribeGate.resolve('晚到的转写');
  await Promise.resolve();
  assert.deepEqual(texts, []);
  assert.deepEqual(errors, []);
  assert.equal(stateWrites.some((w) => w.endsWith('after-unmount')), false);
}

// Case 2: unmount while permission prompt is in flight cancels start before record() runs.
{
  resetHarness();
  recorder.isRecording = false;
  recorder.recordCalls = 0;
  recorder.stopCalls = 0;
  permissionGate = Promise.withResolvers();
  prepareGate = Promise.withResolvers();
  const errors: string[] = [];

  const memo = useVoiceMemo(
    async () => 'ok',
    () => undefined,
    (why) => errors.push(why),
  );
  const starting = memo.start();
  unmountAll();
  permissionGate.resolve({ granted: true });
  prepareGate.resolve();
  await starting;
  assert.equal(recorder.recordCalls, 0, 'unmounted hook must not begin recording');
  assert.equal(recorder.stopCalls, 0, 'idle recorder need not be stopped');
  assert.deepEqual(errors, []);
  assert.equal(stateWrites.some((w) => w.endsWith('after-unmount')), false);
}

// Case 3: synchronous or rejected recorder.stop() on unmount is swallowed safely.
{
  resetHarness();
  recorder.isRecording = false;
  recorder.recordCalls = 0;
  recorder.stopCalls = 0;
  stopShouldThrowSync = true;
  permissionGate = Promise.withResolvers();
  prepareGate = Promise.withResolvers();

  const memo = useVoiceMemo(async () => 'ok', () => undefined);
  const starting = memo.start();
  permissionGate.resolve({ granted: true });
  prepareGate.resolve();
  await starting;
  assert.doesNotThrow(() => unmountAll());
  assert.equal(recorder.stopCalls, 1);
}

// Case 4: the bar tapped and let go while the recorder is being prepared, then held at once:
// the tap gives the recorder back and the hold records, with nothing said about it.
{
  resetHarness();
  recorder.isRecording = false;
  recorder.prepared = false;
  recorder.recordCalls = 0;
  recorder.stopCalls = 0;
  stopShouldThrowSync = false;
  permissionGate = Promise.withResolvers();
  permissionGate.resolve({ granted: true });
  prepareGate = Promise.withResolvers();
  const errors: string[] = [];

  const memo = useVoiceMemo(async () => 'ok', () => undefined, (why) => errors.push(why));
  const tap = memo.start();
  await Bun.sleep(0);
  assert.equal(recorder.prepared, true, 'the tap got as far as preparing');
  memo.cancel();
  const hold = memo.start();
  await Bun.sleep(0);
  prepareGate.resolve();
  await tap;
  await hold;
  assert.deepEqual(errors, []);
  assert.equal(recorder.stopCalls, 1, 'the tap gave the prepared recorder back');
  assert.equal(recorder.recordCalls, 1, 'only the hold records');
  assert.equal(recorder.isRecording, true);
  unmountAll();
}

console.log('ok');
