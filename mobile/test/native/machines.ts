// Keep the real machine store separate from hub.test.ts's process-wide module mock.
import { mock } from 'bun:test';
import { rn } from '../rn';
mock.module('react-native', () => rn());
mock.module('expo-secure-store', () => ({}));
const saved = new Map([
  ['mooring.machines', '{broken'],
  ['mooring.machine.stored', 'kept'],
]);
let writes = 0, deletes = 0;
(globalThis as { localStorage?: unknown }).localStorage = {
  getItem: (key: string) => saved.get(key) ?? null,
  setItem(key: string, value: string) { writes++; saved.set(key, value); },
  removeItem(key: string) { deletes++; saved.delete(key); },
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
await machines.saveMachineRelays({ ...freshPairing, alts: ['wss://second.test'] });
const learned = (await machines.loadMachines()).find(m => m.machine === other.machine)!.alts;
await Promise.all([
  machines.forgetMachine(other.machine),
  machines.saveMachineRelays({ ...freshPairing, alts: ['wss://late.test'] }),
]);
const afterLateHello = (await machines.loadMachines()).map(m => m.machine);
const result = JSON.stringify({
  ...broken, paired, afterForget, freshDevice: fresh.device, learned, afterLateHello,
  finalIndex: JSON.parse(saved.get('mooring.machines')!),
});
if (process.argv[2]) await Bun.write(process.argv[2], result);
else console.log(result);
