// Validates Expo iOS/Android system permission localization in mobile/app.json and mobile/locales/*.json.
import { describe, expect, test } from 'bun:test';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const MOBILE_ROOT = join(import.meta.dir, '..');
const CJK = /[㐀-鿿　-〿＀-￯]/;

type LocaleFile = {
  ios: Record<string, string>;
  android: Record<string, string>;
};

type AppJson = {
  expo: {
    locales?: Record<string, string>;
    ios?: {
      infoPlist?: Record<string, unknown>;
    };
    plugins?: (string | [string, Record<string, unknown>])[];
  };
};

const appJson: AppJson = JSON.parse(readFileSync(join(MOBILE_ROOT, 'app.json'), 'utf8'));

const PLUGIN_TO_PLIST: Record<string, string> = {
  photosPermission: 'NSPhotoLibraryUsageDescription',
  cameraPermission: 'NSCameraUsageDescription',
  microphonePermission: 'NSMicrophoneUsageDescription',
  speechRecognitionPermission: 'NSSpeechRecognitionUsageDescription',
};

describe('mobile/app.json system permission localization', () => {
  test('enables CFBundleAllowMixedLocalizations and maps en / zh-Hans / zh locale files', () => {
    expect(appJson.expo.ios?.infoPlist?.CFBundleAllowMixedLocalizations).toBe(true);
    expect(appJson.expo.locales).toEqual({
      en: './locales/en.json',
      'zh-Hans': './locales/zh-Hans.json',
      zh: './locales/zh-Hans.json',
    });
  });

  test('locale JSON files exist, are valid, and keep 100% key parity across en and zh-Hans', () => {
    const locales = appJson.expo.locales ?? {};
    const parsed = new Map<string, LocaleFile>();

    for (const [lang, relPath] of Object.entries(locales)) {
      const absPath = join(MOBILE_ROOT, relPath);
      expect(existsSync(absPath), `missing locale file for ${lang}: ${relPath}`).toBe(true);
      const data = JSON.parse(readFileSync(absPath, 'utf8')) as LocaleFile;
      expect(data && typeof data === 'object').toBe(true);
      expect(data.ios && typeof data.ios === 'object').toBe(true);
      expect(data.android && typeof data.android === 'object').toBe(true);
      for (const [k, v] of Object.entries(data.ios)) {
        expect(typeof v === 'string' && v.trim().length > 0, `${lang}.ios.${k} must be non-empty`).toBe(true);
      }
      for (const [k, v] of Object.entries(data.android)) {
        expect(typeof v === 'string' && v.trim().length > 0, `${lang}.android.${k} must be non-empty`).toBe(true);
      }
      parsed.set(lang, data);
    }

    const en = parsed.get('en')!;
    const zhHans = parsed.get('zh-Hans')!;
    expect(Object.keys(en.ios).sort()).toEqual(Object.keys(zhHans.ios).sort());
    expect(Object.keys(en.android).sort()).toEqual(Object.keys(zhHans.android).sort());

    // Usage descriptions must be English in en.json and Chinese in zh-Hans.json.
    for (const key of Object.keys(en.ios)) {
      if (!key.endsWith('UsageDescription')) continue;
      expect(CJK.test(en.ios[key]), `en.ios.${key} must not contain CJK`).toBe(false);
      expect(CJK.test(zhHans.ios[key]), `zh-Hans.ios.${key} must contain CJK`).toBe(true);
    }
  });

  test('every app.json permission fallback aligns with locales/en.json and is localized in zh-Hans.json', () => {
    const en = JSON.parse(readFileSync(join(MOBILE_ROOT, 'locales/en.json'), 'utf8')) as LocaleFile;
    const zhHans = JSON.parse(readFileSync(join(MOBILE_ROOT, 'locales/zh-Hans.json'), 'utf8')) as LocaleFile;

    const infoPlist = appJson.expo.ios?.infoPlist ?? {};
    for (const [key, value] of Object.entries(infoPlist)) {
      if (!key.endsWith('UsageDescription')) continue;
      expect(value).toBe(en.ios[key]);
      expect(zhHans.ios[key]).toBeTruthy();
    }

    const covered = new Set<string>(['NSLocalNetworkUsageDescription']);
    for (const plugin of appJson.expo.plugins ?? []) {
      if (!Array.isArray(plugin)) continue;
      const [name, options] = plugin;
      for (const [optKey, plistKey] of Object.entries(PLUGIN_TO_PLIST)) {
        if (typeof options[optKey] !== 'string') continue;
        covered.add(plistKey);
        expect(options[optKey], `${name}.${optKey} fallback must match locales/en.json`).toBe(en.ios[plistKey]);
        expect(zhHans.ios[plistKey], `missing zh-Hans translation for ${plistKey}`).toBeTruthy();
      }
    }

    expect([...covered].sort()).toEqual([
      'NSCameraUsageDescription',
      'NSLocalNetworkUsageDescription',
      'NSMicrophoneUsageDescription',
      'NSPhotoLibraryUsageDescription',
      'NSSpeechRecognitionUsageDescription',
    ]);
  });

  test('Expo config-plugins locale resolver parses mobile/app.json for both iOS and Android', async () => {
    const { getResolvedLocalesAsync } = await import('@expo/config-plugins/build/utils/locales');
    const locales = appJson.expo.locales!;

    const iosResolved = await getResolvedLocalesAsync(MOBILE_ROOT, locales, 'ios');
    expect(Object.keys(iosResolved.localesMap).sort()).toEqual(['en', 'zh', 'zh-Hans']);
    expect(iosResolved.localesMap.en.NSLocalNetworkUsageDescription).toContain('Wi-Fi');
    expect(iosResolved.localesMap['zh-Hans'].NSLocalNetworkUsageDescription).toContain('Wi');
    expect(iosResolved.localesMap['zh-Hans'].NSCameraUsageDescription).toBeTruthy();
    expect(iosResolved.localesMap['zh-Hans'].NSSpeechRecognitionUsageDescription).toBeTruthy();

    const androidResolved = await getResolvedLocalesAsync(MOBILE_ROOT, locales, 'android');
    expect(Object.keys(androidResolved.localesMap).sort()).toEqual(['en', 'zh', 'zh-Hans']);
    expect(androidResolved.localesMap.en.app_name).toBe('Fibo');
    expect(androidResolved.localesMap['zh-Hans'].app_name).toBe('Fibo');
  });
});
