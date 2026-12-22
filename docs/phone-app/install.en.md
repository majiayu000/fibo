# Install the phone app and connect it to your computer (draft)

> Draft: there is no public package yet. Fill in `<version>`, the download link and the checksum before publishing. 中文：[install.md](install.md)

From the phone you can see what your agents are doing, reply, and handle approvals. Everything runs on your computer, so Fibo has to be open there.

## What you need

- A computer with Fibo, in the version that matches the phone app.
- An Android phone on Android 7 or later with a 64-bit ARM processor (nearly every phone of recent years). There is no iPhone version yet.
- A relay, which passes encrypted traffic between your computer and phone. For now you [host your own](../relay/self-host.en.md): a machine with a public IP, a domain, and one command.

## 1. Install the app

1. On the phone, download `Fibo-Android-<version>-arm64-v8a.apk` from Fibo's GitHub release page, and from nowhere else.
2. Open it. Android asks whether your browser may install apps; allow it to continue. You can turn that off again afterwards.
3. In some countries Android says the developer is not verified and asks for a few more confirmations.

If you installed a test version you built yourself, uninstall it first. That removes its pairings, so you will scan again.

## 2. Connect the computer to the relay

1. In Fibo on the computer, open **Settings › Phone & remote**.
2. Enter the relay address and relay secret printed when you set the relay up.
3. Enable it and wait for **Relay connected**.

## 3. Pair

1. On the computer, click the phone button in the title bar and choose **Pair a new phone…**.
2. On the phone, tap **Scan to pair**, allow the camera, and scan the code on the computer.
3. Check the computer's name and the relay address, then tap **Pair**.

**The QR code is a key to your computer.** By default a paired phone has full control of the terminals on it. Don't send anyone a screenshot of the code, and never pair with a link someone sent you.

## If it doesn't connect

| What you see | What to do |
|---|---|
| The computer never shows **Relay connected** | Open `https://<your relay>/healthz` in a browser; it should show `"ok":true`. If not, check the domain, certificate and ports |
| The relay secret is refused | Enter the secret from the relay setup again |
| The versions or protocols don't match | Update both the computer and the phone to the same version. You don't need to pair again |
| The phone says the computer isn't connected | Check that the computer is awake and Fibo is open |
| You lost the phone | On the computer, click the phone button in the title bar and unpair it. It is cut off right away |

## Privacy

- Terminal content, what you type and approvals are encrypted between the computer and the phone. The relay can't read them.
- The relay can see both IP addresses, connection times and traffic volume.
- This version has no lock-screen alerts: open the app to see what's new.
