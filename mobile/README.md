# Fibo phone app

This Expo app is a companion to Fibo on your computer. It currently requires a source build and a [self-hosted relay](../docs/relay/self-host.en.md). There is no public mobile installer or default hosted relay.

For a first Android connection, follow the [build and pairing guide](../docs/phone-app/install.en.md) ([中文](../docs/phone-app/install.md)). It covers both the v0.1.10 desktop release and checkouts with the Android build script.

Use the phone and desktop from the same commit. Remote protocol 2 refuses mismatched versions with an update message. After updating the desktop files, reopen Fibo so its running host also has the chat approval guard. Updating a file alone does not update an existing process.

## Build and check

Install Bun, then run from this directory:

```sh
bun install --frozen-lockfile
bun test
bun run typecheck
```

For Android, install Node.js, the Android SDK and JDK 17, set `ANDROID_HOME` and `JAVA_HOME`, then:

```sh
bash tools/build-android.sh
```

The APK and a manifest are in `target/android/` at the repository root. It targets arm64 phones; set `FIBO_ANDROID_ABIS` for others. The **Android package** workflow makes the same file. Both sign with React Native's public debug key, so the APK is for your own testing: don't hand it out. See [release preparation](../docs/phone-app/release-prep.md) for release signing. To build and install a development version directly on a connected phone, use `bunx expo run:android` from `mobile/`.

For iOS, use macOS with Xcode and `bunx expo run:ios`; running on an iPhone requires your own signing configuration. Generated `android/` and `ios/` directories are not source files: configure native behavior in `app.json` and Expo config plugins.

## Connect

Open Settings › Phone & remote on the computer, enter your relay URL and registration key, enable it, and scan the pairing QR code with the app. The registration key admits computers to your relay; the QR pairs one phone. Keep both private.

Messages wait while an approval or folder-trust prompt is open. Answer that prompt explicitly first. If versions differ, update both apps; do not re-pair to work around a version error.

Unit tests and web previews do not verify native storage, authentication, image picking, or keyboard behavior. Use the full [real-phone walkthrough](../docs/phone-app/walkthrough.md) before accepting a candidate.

## Optional phone notifications

A normal source build needs no push project or credentials. For a push-enabled build, use the [Expo SDK 58 notification plugin](https://docs.expo.dev/versions/v58.0.0/sdk/notifications/) with the public Expo project UUID in `FIBO_PUSH_PROJECT_ID` or `extra.eas.projectId`. Set `FIBO_PUSH_GOOGLE_SERVICES_FILE` to the Android Firebase client configuration file for `dev.mooring.mobile`. Keep the FCM v1 service account and APNs signing key in [Expo credentials](https://docs.expo.dev/push-notifications/push-notifications-setup/). Rebuild the native app. Expo Go and web previews do not register.

A compatible computer and authenticated push relay must be configured separately. Choose a computer in **Me → Notifications** and grant OS notification permission. Each pairing starts off. The selected computer receives this installation’s delivery token, project ID, language, time offset and alert choices. The relay and Expo receive the token, generic event metadata and a per-event opaque identifier and proof. They do not receive commands, file paths or chat messages. Registration confirms only that the computer saved these preferences.

Opening a notification fetches the current conversation over the original encrypted connection. **Allow once** is available only for a uniquely identified, authenticated OpenCode read of one file. Review the exact path and confirm in the foreground. Other alerts open the conversation for manual review. No notification sends terminal keys. Turning alerts off syncs to the original computer on any supported paired connection. When removing a computer or replacing a pairing, the app first tries to obtain that computer’s acknowledgement. If it is offline or the result is uncertain, keep the pairing to retry, or explicitly choose local-only removal and revoke the old pairing on the computer. Revoking OS permission queues a stop for every selected pairing. Disabling the last pairing or losing permission also requests removal of Expo automatic token registration. Settings show a pending cleanup until it succeeds, with retries at startup and on return to the foreground. A notification already in transit or accepted by Expo or the OS may still arrive.
