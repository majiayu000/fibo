const { AndroidConfig, withAndroidManifest, withMainActivity } = require('expo/config-plugins');

// Recreating the activity replays the launch URL, including a dismissed pairing link.
module.exports = function withAndroidFontScale(config) {
  config = withAndroidManifest(config, mod => {
    const { $ } = AndroidConfig.Manifest.getMainActivityOrThrow(mod.modResults);
    const changes = new Set($['android:configChanges']?.split('|'));
    changes.add('fontScale');
    $['android:configChanges'] = [...changes].join('|');
    return mod;
  });

  return withMainActivity(config, mod => {
    const activity = mod.modResults;
    if (activity.contents.includes('private var fiboFontScale')) return mod;
    const { addImports, appendContentsInsideDeclarationBlock: append } = AndroidConfig.CodeMod;
    const source = addImports(activity.contents, ['android.content.res.Configuration', 'android.view.View.MeasureSpec'], false);
    const initialized = append(source, 'override fun onCreate', '  fiboFontScale = resources.configuration.fontScale\n  ');
    activity.contents = append(initialized, 'class MainActivity', `
  private var fiboFontScale = 0f

  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    if (fiboFontScale == newConfig.fontScale) return
    fiboFontScale = newConfig.fontScale
    val root = reactDelegate?.reactRootView ?: return
    if (!root.isLaidOut) return

    // Fabric skips an unchanged width. Measure within the same bounds, then
    // restore the exact width before drawing. Keep the navigator and input alive.
    val height = MeasureSpec.makeMeasureSpec(root.height, MeasureSpec.EXACTLY)
    root.measure(MeasureSpec.makeMeasureSpec(root.width, MeasureSpec.AT_MOST), height)
    root.measure(MeasureSpec.makeMeasureSpec(root.width, MeasureSpec.EXACTLY), height)
    root.requestLayout()
  }
`);
    return mod;
  });
};
