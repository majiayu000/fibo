const { AndroidConfig, withAndroidManifest, withMainActivity } = require('expo/config-plugins');

// Recreating the activity replays the launch URL, including a dismissed pairing link.
module.exports = function withAndroidFontScale(config) {
  config = withAndroidManifest(config, mod => {
    const { $ } = AndroidConfig.Manifest.getMainActivityOrThrow(mod.modResults);
    const changes = new Set($['android:configChanges']?.split('|'));
    changes.add('fontScale');
    changes.add('density');
    $['android:configChanges'] = [...changes].join('|');
    return mod;
  });

  return withMainActivity(config, mod => {
    const activity = mod.modResults;
    const { addImports, appendContentsInsideDeclarationBlock: append } = AndroidConfig.CodeMod;
    if (!activity.contents.includes('private fun Intent.isFiboLink()')) {
      const create = 'super.onCreate(null)';
      if (!activity.contents.includes(create)) throw new Error('Cannot find MainActivity.onCreate in the Expo template');
      const source = addImports(activity.contents, ['android.content.Intent'], false);
      const guarded = source.replace(create, `// Android restores the old launch intent. Clear the shared object in
    // place before React can read it from either activity.
    if (savedInstanceState != null && intent?.isFiboLink() == true) intent.data = null
    ${create}`);
      activity.contents = append(guarded, 'class MainActivity', `
  private fun Intent.isFiboLink() = action == Intent.ACTION_VIEW && scheme == "mooring"

  override fun onNewIntent(next: Intent) {
    // A fresh tap can arrive before the JS link listener is running.
    if (next.isFiboLink()) setIntent(next)
    super.onNewIntent(next)
  }
`);
    }
    if (activity.contents.includes('private var fiboFontScale')) return mod;
    const source = addImports(activity.contents, ['android.content.res.Configuration', 'android.view.View.MeasureSpec', 'android.widget.EditText'], false);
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
    val editor = currentFocus as? EditText
    val height = MeasureSpec.makeMeasureSpec(root.height, MeasureSpec.EXACTLY)
    root.measure(MeasureSpec.makeMeasureSpec(root.width, MeasureSpec.AT_MOST), height)
    root.measure(MeasureSpec.makeMeasureSpec(root.width, MeasureSpec.EXACTLY), height)
    root.requestLayout()
    // In keyboard navigation mode a remeasure can focus the first button.
    if (editor?.isAttachedToWindow == true && !editor.hasFocus()) editor.requestFocus()
  }
`);
    return mod;
  });
};
