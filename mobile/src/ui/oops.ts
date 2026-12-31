import { Alert, Platform } from 'react-native';
import { tr } from '../i18n';

/** Shows an error the way the platform does. */
export function oops(text: string) {
  if (Platform.OS === 'web') globalThis.alert?.(text);
  // Without a button of its own Android writes 「OK」, in the App's Chinese too.
  else Alert.alert('', text, [{ text: tr('知道了') }]);
}
