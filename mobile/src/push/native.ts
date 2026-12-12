// Loaded only for a configured native build. A web preview, Expo Go and older binaries
// without the module must still be able to open Fibo and turn off an old subscription.
import { isRunningInExpoGo, requireOptionalNativeModule } from 'expo';
import Constants from 'expo-constants';
import type { DevicePushToken, Notification, NotificationResponse } from 'expo-notifications';
import { Platform } from 'react-native';
import { tr } from '../i18n';
import { type Token, validToken } from './registration';
import { ALLOW, CATEGORY, type Tap, parseTap } from './response';

type SDK = typeof import('expo-notifications');

export function nativePush() {
  const extra = Constants.expoConfig?.extra;
  const project = extra?.eas?.projectId ?? Constants.easConfig?.projectId;
  if (Platform.OS !== 'ios' && Platform.OS !== 'android') return null;
  if (process.env.EXPO_PUBLIC_FIXTURE || typeof project !== 'string' || !/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(project)
    || (Platform.OS === 'android' ? !extra?.fiboPushAndroid : !extra?.fiboPushIos) || isRunningInExpoGo()) return null;
  try {
    if (!requireOptionalNativeModule('ExpoPushTokenManager')) return null;
    const sdk: SDK = require('expo-notifications');
    return new NativePush(sdk, project, Platform.OS);
  } catch {
    return null;
  }
}

export class NativePush {
  private getting?: Promise<Token>;
  private device?: DevicePushToken;
  private seen = new Set<string>();

  constructor(private sdk: SDK, private projectId: string, private platform: 'android' | 'ios') {}

  /** Only a user turning on a specific computer is allowed to request permission. */
  async permission(prompt: boolean): Promise<'ok' | 'permission' | 'build'> {
    const sdk = this.sdk;
    try {
      if (this.platform === 'android') {
        const channel = await sdk.setNotificationChannelAsync('fibo', {
          name: 'Fibo', importance: sdk.AndroidImportance.HIGH,
          lockscreenVisibility: sdk.AndroidNotificationVisibility.PRIVATE,
        });
        if (channel?.importance === sdk.AndroidImportance.NONE) return 'permission';
      }
      let permission = await sdk.getPermissionsAsync();
      if (prompt && !permission.granted && permission.canAskAgain) permission = await sdk.requestPermissionsAsync();
      return permission.granted ? 'ok' : 'permission';
    } catch {
      return 'build';
    }
  }

  /** Concurrent pairings share one token acquisition. Never store it in a settings file. */
  obtain(): Promise<Token> {
    if (!this.getting) {
      const work = this.getToken();
      this.getting = work;
      void work.finally(() => { if (this.getting === work) this.getting = undefined; });
    }
    return this.getting;
  }

  private async getToken(): Promise<Token> {
    const permission = await this.permission(false);
    if (permission !== 'ok') return permission;
    try {
      await this.sdk.setNotificationCategoryAsync(CATEGORY, [{
        identifier: ALLOW, buttonTitle: tr('允许一次'),
        options: { opensAppToForeground: true, isAuthenticationRequired: true },
      }]);
    } catch {
      return 'build';
    }
    try {
      const result = await this.sdk.getExpoPushTokenAsync({
        projectId: this.projectId, ...(this.device && { devicePushToken: this.device }),
      });
      return result.type === 'expo' && validToken(result.data) ? { token: result.data, project: this.projectId } : 'token';
    } catch {
      return 'token';
    }
  }

  observe(accept: (tap: Tap) => boolean, receive: (tap: Tap) => void, renew: () => void) {
    const sdk = this.sdk;
    const parse = (n: Notification, action: string) => {
      const content = n?.request?.content;
      return parseTap(content?.data, action, content?.categoryIdentifier, sdk.DEFAULT_ACTION_IDENTIFIER);
    };
    const handle = (response: NotificationResponse) => {
      const tap = parse(response.notification, response.actionIdentifier);
      // Both the initial response and the live listener can report the same interaction.
      if (tap && !this.seen.has(tap.notice) && accept(tap)) {
        this.seen.add(tap.notice);
        if (this.seen.size > 128) this.seen.delete(this.seen.values().next().value!);
        receive(tap);
      }
      try {
        sdk.clearLastNotificationResponse();
      } catch {
        // The host consumes the ID too. Never treat a clear failure as authority to retry.
      }
    };
    const subs: { remove(): void }[] = [];
    const stop = () => {
      for (const sub of subs) sub.remove();
      sdk.setNotificationHandler(null);
    };
    try {
      sdk.setNotificationHandler({
        handleNotification: async n => {
          const tap = parse(n, sdk.DEFAULT_ACTION_IDENTIFIER);
          const show = !!tap && accept(tap);
          return { shouldShowBanner: show, shouldShowList: show, shouldPlaySound: show, shouldSetBadge: false };
        },
      });
      subs.push(sdk.addNotificationResponseReceivedListener(handle));
      subs.push(sdk.addPushTokenListener(device => {
        // Passing the native token back avoids recursively requesting another native token.
        if (this.device?.data === device.data) return;
        this.device = device;
        this.getting = undefined;
        renew();
      }));
      const initial = sdk.getLastNotificationResponse();
      if (initial) handle(initial);
      return stop;
    } catch {
      stop();
      return null;
    }
  }
}
