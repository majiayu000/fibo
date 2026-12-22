// Local builds without an Expo project keep working without APNs signing or Firebase files.
// Only the public project identifier and a boolean reach the app through extra.
module.exports = ({ config }) => {
  const projectId = process.env.FIBO_PUSH_PROJECT_ID || config.extra?.eas?.projectId;
  // Expo also applies its built-in notification plugin when the package is merely
  // installed. Explicitly turn APNs off for the ordinary unsigned/local source build.
  if (!projectId) return {
    ...config,
    plugins: [...config.plugins, ['expo-notifications', { enableRemoteNotifications: false }]],
  };
  const googleServicesFile = process.env.FIBO_PUSH_GOOGLE_SERVICES_FILE || config.android?.googleServicesFile;
  return {
    ...config,
    android: { ...config.android, ...(googleServicesFile && { googleServicesFile }) },
    extra: {
      ...config.extra,
      eas: { ...config.extra?.eas, projectId },
      fiboPushAndroid: Boolean(googleServicesFile),
      fiboPushIos: true,
    },
    plugins: [
      ...config.plugins,
      ['expo-notifications', { defaultChannel: 'fibo' }],
      ...(googleServicesFile ? ['./plugins/withApprovalNotifications'] : []),
    ],
  };
};
