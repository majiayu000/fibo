import { expect, test } from 'bun:test';
import { joinSpoken } from '../src/ui/spoken';

test('dictation joins what was heard onto the box without doubling or gluing words', () => {
  expect(joinSpoken('', '  帮我跑测试 ')).toBe('帮我跑测试');
  expect(joinSpoken('先看看', '日志')).toBe('先看看日志');
  expect(joinSpoken('run the', 'tests')).toBe('run the tests');
  expect(joinSpoken('fix #12', '然后提交')).toBe('fix #12然后提交');
  expect(joinSpoken('第一行\n', 'second')).toBe('第一行\nsecond');
  expect(joinSpoken('keep', '   ')).toBe('keep');
});

test('dictation joins supplementary Han characters at either edge without a stray space', () => {
  expect(joinSpoken('find', '  𠮷田 ')).toBe('find𠮷田');
  expect(joinSpoken('名字𠮷', 'test')).toBe('名字𠮷test');
  expect(joinSpoken('search', '𰻞𰻞面')).toBe('search𰻞𰻞面');
  expect(joinSpoken('丽', 'version')).toBe('丽version');
  expect(joinSpoken('𠮷A', 'B𠮷')).toBe('𠮷A B𠮷');
  expect(joinSpoken('hello', '🚀')).toBe('hello 🚀');
  expect(joinSpoken('🚀', 'again')).toBe('🚀 again');
});
