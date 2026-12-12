// Keep the real machine store separate from hub.test.ts's process-wide module mock.
import { mock } from 'bun:test';
import { rn } from '../rn';
import { setLanguage } from '../../src/i18n';
setLanguage('zh');
mock.module('react-native', () => rn());
mock.module('expo-secure-store', () => ({}));
const saved = new Map([
  ['mooring.machines', '{broken'],
  ['mooring.machine.stored', 'kept'],
]);
let writes = 0, deletes = 0;
let indexFailure = false;
let credentialDeletionFailure = false;
(globalThis as { localStorage?: unknown }).localStorage = {
  getItem: (key: string) => saved.get(key) ?? null,
  setItem(key: string, value: string) {
    if (key === 'mooring.machines' && indexFailure) throw new Error('index write failed');
    writes++;
    saved.set(key, value);
  },
  removeItem(key: string) {
    if (credentialDeletionFailure) throw new Error('credential deletion failed');
    deletes++;
    saved.delete(key);
  },
};
const machines = await import('../../src/store/machines');
const link = { machine: 'stored', name: 'Mac', device: 'phone', relay: 'wss://example.test', code: new Uint8Array(32), key: new Uint8Array(32) };
const saveRejected = await machines.saveMachine(link).then(() => false, () => true);
const forgetRejected = await machines.forgetMachine('stored').then(() => false, () => true);
const broken = {
  saveRejected, forgetRejected, writes, deletes,
  index: saved.get('mooring.machines'), machine: saved.get('mooring.machine.stored'),
};
saved.clear();
const other = { ...link, machine: 'other', name: 'Other' };
await Promise.all([machines.saveMachine(link), machines.saveMachine(other)]);
const paired = (await machines.loadMachines()).map(m => m.machine);
await Promise.all([
  machines.forgetMachine(link.machine),
  machines.saveMachine({ ...other, name: 'Updated' }),
  machines.saveMachine({ ...other, machine: 'third', name: 'Third' }),
]);
const afterForget = (await machines.loadMachines()).map(m => [m.machine, m.name]);
const freshPairing = { ...other, device: 'new-phone' };
await Promise.all([
  machines.saveMachine(freshPairing),
  machines.saveMachineRelays({ ...other, alts: ['wss://obsolete.test'] }),
]);
const fresh = (await machines.loadMachines()).find(m => m.machine === other.machine)!;
// A queued removal for the old credential must not delete a completed replacement.
const staleRemoval = await machines.forgetMachine(other.machine, other).then(() => 'deleted', e => e.message);
const retained = (await machines.loadMachines()).map(m => [m.machine, m.device]);
await machines.saveMachineRelays({ ...freshPairing, alts: ['wss://second.test'] });
const learned = (await machines.loadMachines()).find(m => m.machine === other.machine)!.alts;
await Promise.all([
  machines.forgetMachine(other.machine),
  machines.saveMachineRelays({ ...freshPairing, alts: ['wss://late.test'] }),
]);
const afterLateHello = (await machines.loadMachines()).map(m => m.machine);
await machines.saveMachine(freshPairing);
indexFailure = true;
const rejectedForget = await machines.forgetMachine(other.machine).then(() => false, () => true);
const stillPaired = (await machines.loadMachines()).some(m => m.device === 'new-phone');
const neverPaired = { ...other, machine: 'new-machine' };
const rejectedPair = await machines.saveMachine(neverPaired).then(() => false, () => true);
const cleaned = !saved.has('mooring.machine.new-machine');
indexFailure = false;
credentialDeletionFailure = true;
await machines.forgetMachine(other.machine);
const removedDespiteCleanupError = (await machines.loadMachines()).every(m => m.machine !== other.machine);
const result = JSON.stringify({
  rejectedForget, stillPaired, rejectedPair, cleaned, removedDespiteCleanupError,
  ...broken, paired, afterForget, freshDevice: fresh.device, learned, afterLateHello, staleRemoval, retained,
  finalIndex: JSON.parse(saved.get('mooring.machines')!),
});
if (process.argv[2]) await Bun.write(process.argv[2], result);
else console.log(result);
