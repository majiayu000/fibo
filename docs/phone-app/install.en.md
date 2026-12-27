# Build Fibo for Android and connect to your computer

[中文](install.md)

There is no public APK or default relay. Build a test APK on your computer and connect both devices to a [self-hosted relay](../relay/self-host.en.md). Your agents run on the computer. Keep it awake with Fibo open.

## 1. Build and install

These steps target 64-bit ARM phones running Android 7 or later. Install Git, Bun, Node.js (e.g. 24.14), JDK 17 and the Android SDK with Platform 37 and Build Tools. Set `JAVA_HOME` to the JDK directory and `ANDROID_HOME` to the SDK directory. Use the same commit for both apps. Choose one path below.

**For the v0.1.10 desktop release**, build from the [matching tag](https://github.com/majiayu000/fibo/tree/v0.1.10/mobile). This tag predates the build script.

```sh
git clone --depth 1 --branch v0.1.10 https://github.com/majiayu000/fibo fibo-phone &&
cd fibo-phone/mobile &&
bun install --frozen-lockfile &&
CI=1 bunx expo prebuild --platform android --no-install &&
cd android &&
./gradlew assembleRelease --no-daemon -PreactNativeArchitectures=arm64-v8a
```

From the current directory, the APK is at `app/build/outputs/apk/release/app-release.apk`.

**For a desktop built from source**, if the same commit includes the build script, run it at the root of a clean checkout. It recreates `mobile/android/` and `target/android/` and writes `target/android/Fibo-Android-<version>-arm64-v8a-test.apk` and `build-manifest.txt`.

```sh
bash mobile/tools/build-android.sh
```

Transfer your APK to your phone and open it to install. Both builds use a public debug signing key. Keep the APK for your own tests and decline updates from others even if the signature matches. If Android reports a signing conflict, check where the old app came from first. Uninstalling clears local pairings and drafts.

## 2. Connect the computer to the relay

Choose one deployment for your network.

- To try it on your own computer, follow [LAN or Tailscale only](../relay/self-host.en.md#lan-or-tailscale-only). Use plain HTTP only on trusted networks. Include `http://` and the port in the address.
- For a public HTTPS relay, follow the [server setup](../relay/self-host.en.md) in a separate checkout of current main. The v0.1.10 tag does not include `packaging/relay/up.sh`.

On the computer, open **Settings › Phone & remote**, enter the relay address and registration key, enable it and wait for **Relay connected**. Only the computer needs the registration key.

## 3. Pair

1. On the computer, click the phone button in the title bar and choose **Pair a new phone…**. Check the name and access level, then generate the QR code.
2. Within 10 minutes, open Fibo on the phone, tap **Scan to pair**, allow the camera, and scan the code on the computer.
3. Check the computer's name and the relay address, then tap **Pair**. You should now be able to open the computer’s session list on your phone.

**After the first scan, the code stays valid until you unpair the phone.** The default access is **Full control**. To follow progress only, choose **View only** before pairing. Keep the code private. If it leaks, unpair the phone immediately.

## If it doesn't connect

| What you see | What to do |
|---|---|
| The computer never shows **Relay connected** | Append `/healthz` to the relay address and check for `"ok":true`. If unreachable, check the address, certificate and ports |
| The relay secret is refused | Enter the secret from the relay setup again |
| The versions or protocols don't match | Update both apps to the same commit and reopen Fibo on the computer. Keep the existing pairing |
| The phone says the computer isn't connected | Open the relay’s `/healthz` on your phone, then check that the computer is awake and Fibo is open |
| You lost the phone | On the computer, click the phone button in the title bar and unpair it. It is cut off right away |

## Privacy

- Terminal content, what you type and approvals are encrypted between the computer and the phone. The relay can't read them.
- The relay can see both IP addresses, connection times and traffic volume.
- A standard source build has no push alerts. Open the app to check for new messages.
