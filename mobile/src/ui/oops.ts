import { Alert, Platform } from 'react-native';

/** Shows an error the way the platform does. */
export function oops(text: string) {
  if (Platform.OS === 'web') globalThis.alert?.(text);
  else Alert.alert('', text);
}
