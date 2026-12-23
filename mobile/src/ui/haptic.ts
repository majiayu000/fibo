// A tick under the finger: the microphone is on from here (user, 2026-12-23: 「按下立刻开始录、加震动」).
// Android's impact is a plain Vibrator pulse, so it is felt whatever the system's touch-feedback
// setting says; its heavy one is still short and soft (60 ms at about a quarter strength).
import * as Haptics from 'expo-haptics';
import { Platform } from 'react-native';

export function tick() {
  const style = Platform.OS === 'android' ? Haptics.ImpactFeedbackStyle.Heavy : Haptics.ImpactFeedbackStyle.Medium;
  // A browser, or a phone with no motor: nothing to feel, nothing to say.
  void Haptics.impactAsync(style).catch(() => undefined);
}
