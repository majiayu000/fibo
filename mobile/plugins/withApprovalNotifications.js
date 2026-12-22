const { AndroidConfig, withAndroidManifest, withAppBuildGradle } = require('expo/config-plugins');

module.exports = function withApprovalNotifications(config) {
  config = withAndroidManifest(config, mod => {
    const app = AndroidConfig.Manifest.getMainApplicationOrThrow(mod.modResults);
    const name = '.ApprovalMessagingService';
    app.service = (app.service ?? []).filter(service => service.$['android:name'] !== name);
    // The app's filter has priority 0, ahead of Expo's -1 and Firebase's -500.
    app.service.push({
      $: { 'android:name': name, 'android:exported': 'false' },
      'intent-filter': [{ action: [{ $: { 'android:name': 'com.google.firebase.MESSAGING_EVENT' } }] }],
    });
    return mod;
  });

  return withAppBuildGradle(config, mod => {
    // Expo includes Firebase Messaging at runtime. Its base service is also needed at compile time.
    const source = "android.sourceSets.main.java.srcDir('../../plugins/approval')";
    if (!mod.modResults.contents.includes(source)) {
      mod.modResults.contents += `\n${source}\ndependencies { compileOnly 'com.google.firebase:firebase-messaging:25.0.1' }\n`;
    }
    return mod;
  });
};
