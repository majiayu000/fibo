import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';

// A fresh Activity reads its launch URL again, even after the user navigated away.
test('Android prebuild adds fontScale only to MainActivity and keeps the approval service', async () => {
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
  const { manifest } = withPlugins({ _internal: { projectRoot } }, local).mods.android;
  const other = { $: { 'android:name': '.OtherActivity', 'android:configChanges': 'screenSize' } };
  const main = {
    $: { 'android:name': '.MainActivity', 'android:configChanges': 'orientation|uiMode', 'android:launchMode': 'singleTask' },
  };
  const app = { $: { 'android:name': '.MainApplication' }, activity: [other, main] };
  const modRequest = { projectRoot, platform: 'android', modName: 'manifest' };
  const first = await manifest({ modResults: { manifest: { application: [app] } }, modRequest });
  const second = await manifest({ modResults: first.modResults, modRequest });
  const result = second.modResults.manifest.application[0];
  expect(result.activity[1].$['android:configChanges']).toBe('orientation|uiMode|fontScale');
  expect(result.activity[1].$['android:launchMode']).toBe('singleTask');
  expect(result.activity[0].$['android:configChanges']).toBe('screenSize');
  expect(result.service[0].$['android:name']).toBe('.ApprovalMessagingService');
});

// Other changes like the display size or language can still rebuild the page.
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
