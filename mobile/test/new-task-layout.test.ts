// 2026-11-18 real-device finding (L69): choosing a directory outside any space adds
// SpaceField's warning and add-space row, lengthening the new-task form. The ScrollView must
// own flexible vertical space with bottom clearance while the bottom Composer sits strictly
// outside the ScrollView in a non-overlapping footer inside KeyboardSafe.
import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { NEW_TASK_LAYOUT } from '../src/ui/newTaskLayout';

test('new-task layout keeps ScrollView flexible with bottom clearance and non-overlapping footer', () => {
  expect(NEW_TASK_LAYOUT.scroll.flex).toBe(1);
  expect(NEW_TASK_LAYOUT.scroll.minHeight).toBe(0);
  expect(NEW_TASK_LAYOUT.scrollContent.paddingBottom).toBeGreaterThanOrEqual(28);
  expect(NEW_TASK_LAYOUT.footer.flexShrink).toBe(0);
  expect(NEW_TASK_LAYOUT.footer.paddingTop).toBeGreaterThanOrEqual(8);
  expect('position' in NEW_TASK_LAYOUT.footer).toBe(false);
});

test('new-task screen keeps Composer in the bottom footer outside ScrollView inside KeyboardSafe', () => {
  const source = readFileSync(new URL('../src/app/new.tsx', import.meta.url), 'utf8');
  const safeOpen = source.indexOf('<KeyboardSafe');
  const scrollOpen = source.indexOf('<ScrollView style={NEW_TASK_LAYOUT.scroll}');
  const scrollClose = source.indexOf('</ScrollView>');
  const footerOpen = source.indexOf('<View style={NEW_TASK_LAYOUT.footer}>');
  const composerOpen = source.indexOf('<Composer');
  const safeClose = source.indexOf('</KeyboardSafe>');

  expect(safeOpen).toBeGreaterThan(-1);
  expect(scrollOpen).toBeGreaterThan(safeOpen);
  expect(scrollClose).toBeGreaterThan(scrollOpen);
  expect(footerOpen).toBeGreaterThan(scrollClose);
  expect(composerOpen).toBeGreaterThan(footerOpen);
  expect(safeClose).toBeGreaterThan(composerOpen);
  expect(source).toContain('contentContainerStyle={NEW_TASK_LAYOUT.scrollContent}');
});
