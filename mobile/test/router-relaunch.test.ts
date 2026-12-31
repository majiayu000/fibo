import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

// A fresh Activity reads its launch URL again, even after the user navigated away.
test('Android prebuild handles display resizing only in MainActivity and keeps the approval service', async () => {
  const { expo } = require('../app.json');
  const config = require('../app.config.js')({
    config: {
      ...expo,
      extra: { eas: { projectId: 'fixture' } },
      android: { ...expo.android, googleServicesFile: 'fixture.json' },
    },
  });
  const local = config.plugins.filter((p: unknown) => typeof p === 'string' && p.startsWith('./plugins/'));
  const projectRoot = new URL('..', import.meta.url).pathname;
  const { withPlugins } = require('expo/config-plugins');
  const { manifest, mainActivity } = withPlugins({ _internal: { projectRoot } }, local).mods.android;
  const other = { $: { 'android:name': '.OtherActivity', 'android:configChanges': 'screenSize' } };
  const main = {
    $: { 'android:name': '.MainActivity', 'android:configChanges': 'orientation|uiMode', 'android:launchMode': 'singleTask' },
  };
  const app = { $: { 'android:name': '.MainApplication' }, activity: [other, main] };
  const modRequest = { projectRoot, platform: 'android', modName: 'manifest' };
  const first = await manifest({ modResults: { manifest: { application: [app] } }, modRequest });
  const second = await manifest({ modResults: first.modResults, modRequest });
  const result = second.modResults.manifest.application[0];
  expect(result.activity[1].$['android:configChanges']).toBe('orientation|uiMode|fontScale|density');
  expect(result.activity[1].$['android:launchMode']).toBe('singleTask');
  expect(result.activity[0].$['android:configChanges']).toBe('screenSize');
  expect(result.service[0].$['android:name']).toBe('.ApprovalMessagingService');

  // Re-running prebuild must keep the template's callbacks and add one resize handler.
  const activity = `package dev.mooring.mobile

class MainActivity : ReactActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(null)
  }
}
`;
  const request = { ...modRequest, modName: 'mainActivity' };
  const once = await mainActivity({ modResults: { contents: activity, language: 'kt' }, modRequest: request });
  const generated = once.modResults.contents;
  const twice = await mainActivity({ modResults: once.modResults, modRequest: request });
  expect(twice.modResults.contents).toBe(generated);
  // Keep bold text under Android's control. A warm recreation must not
  // re-open an old link, even when prebuild already added font scaling.
  const beforeCreate = generated.slice(0, generated.indexOf('super.onCreate(null)'));
  expect(beforeCreate).toContain('if (savedInstanceState != null && intent?.isFiboLink() == true) intent.data = null');
  expect(generated).toContain('super.onCreate(null)');
  expect(generated).toContain('action == Intent.ACTION_VIEW && scheme == "mooring"');
  const incoming = generated.slice(generated.indexOf('override fun onNewIntent'), generated.indexOf('super.onNewIntent(next)'));
  expect(incoming).toContain('if (next.isFiboLink()) setIntent(next)');
  expect(generated).toContain('super.onNewIntent(next)');
  const prior = activity.replace('class MainActivity : ReactActivity() {', 'class MainActivity : ReactActivity() {\n  private var fiboFontScale = 0f');
  const upgraded = await mainActivity({ modResults: { contents: prior, language: 'kt' }, modRequest: request });
  expect(upgraded.modResults.contents.match(/override fun onNewIntent/g)).toHaveLength(1);
  expect(generated).toContain('super.onConfigurationChanged(newConfig)');
  expect(generated).toContain('resources.configuration.fontScale');
  const widthModes = [...generated.matchAll(/root\.width, MeasureSpec\.(\w+)/g)].map(match => match[1]);
  expect(widthModes).toEqual(['AT_MOST', 'EXACTLY']);
  const capture = generated.indexOf('currentFocus as? EditText');
  expect(capture).toBeGreaterThan(0);
  expect(capture).toBeLessThan(generated.indexOf('root.measure('));
  // System settings can hide the window while the same input is still attached.
  expect(generated).toContain('editor?.isAttachedToWindow');
  expect(generated.indexOf('editor.requestFocus()')).toBeGreaterThan(generated.lastIndexOf('root.measure('));
});

// Other changes like bold text or language can still rebuild the page.
// With expo-router before 58.0.33 the next tap on any row then crashed it.
test('a tap still opens a page after Android rebuilt it under the open App', () => {
  const output = execFileSync(process.execPath, [new URL('./native/router-relaunch.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 10_000,
  });
  expect(JSON.parse(output)).toEqual({
    before: 'old', both: 'new', relaunched: 'new',
    closed: 'The imperative router is unavailable before the first render has finished.',
    lateBound: 'new', lateGone: 'new',
  });
});

test('a fresh tap on a cancelled pairing link asks again, without resetting manual input', () => {
  const output = execFileSync(process.execPath, [new URL('./native/pair-reopen.ts', import.meta.url).pathname], {
    cwd: new URL('..', import.meta.url).pathname, encoding: 'utf8', timeout: 5_000,
  });
  expect(JSON.parse(output)).toEqual({
    first: true, cancelled: false, preserved: 'fixture-paste', again: true,
    invalid: false, pasted: true, afterPaste: false, value: 'new-paste',
  });
});
