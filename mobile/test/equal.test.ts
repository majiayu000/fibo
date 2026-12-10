import { expect, test } from 'bun:test';
import { deepEqual } from '../src/remote/equal';

test('deepEqual compares primitives, arrays, Uint8Arrays and plain objects structurally', () => {
  expect(deepEqual(1, 1)).toBe(true);
  expect(deepEqual(NaN, NaN)).toBe(true);
  expect(deepEqual('a', 'b')).toBe(false);
  expect(deepEqual(null, {})).toBe(false);
  expect(deepEqual([1, { a: 'x' }], [1, { a: 'x' }])).toBe(true);
  expect(deepEqual([1, { a: 'x' }], [1, { a: 'y' }])).toBe(false);
  expect(deepEqual([1], { 0: 1 })).toBe(false);
  expect(deepEqual(new Uint8Array([1, 2, 3]), new Uint8Array([1, 2, 3]))).toBe(true);
  expect(deepEqual(new Uint8Array([1, 2, 3]), new Uint8Array([1, 2, 4]))).toBe(false);
  expect(deepEqual(new Uint8Array([1, 2]), [1, 2])).toBe(false);
  // Matches JSON.stringify semantics for omitted vs explicit-undefined keys.
  expect(deepEqual({ a: 1, b: undefined }, { a: 1 })).toBe(true);
  expect(deepEqual({ a: 1 }, { a: 1, b: undefined })).toBe(true);
  expect(deepEqual({ a: 1, b: undefined }, { a: 1, c: 2 })).toBe(false);
});
