const { AndroidConfig, withAndroidManifest } = require('expo/config-plugins');

// React Native updates the text in place. Recreating the activity would reopen its launch link.
module.exports = function withAndroidFontScale(config) {
  return withAndroidManifest(config, mod => {
    const { $ } = AndroidConfig.Manifest.getMainActivityOrThrow(mod.modResults);
    const changes = new Set($['android:configChanges']?.split('|'));
    changes.add('fontScale');
    $['android:configChanges'] = [...changes].join('|');
    return mod;
  });
};
