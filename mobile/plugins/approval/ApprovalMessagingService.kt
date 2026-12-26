package dev.mooring.mobile

import android.content.Intent
import com.google.firebase.messaging.RemoteMessage
import expo.modules.notifications.service.ExpoFirebaseMessagingService

private const val APPROVAL_ALERT = "dev.mooring.mobile.APPROVAL_ALERT"

class ApprovalMessagingService : ExpoFirebaseMessagingService() {
  override fun handleIntent(intent: Intent) {
    // FCM auto-displays background alerts before Expo can attach category actions.
    // Hide the notification only during FCM dispatch, keeping its duplicate check.
    if (intent.getStringExtra("categoryId") == "fiboApproval" &&
      !intent.getStringExtra("message").isNullOrEmpty() &&
      (intent.getStringExtra("gcm.n.e") == "1" || intent.getStringExtra("gcm.notification.e") == "1")
    ) {
      intent.putExtra(APPROVAL_ALERT, true)
      intent.removeExtra("gcm.n.e")
      intent.removeExtra("gcm.notification.e")
    }
    super.handleIntent(intent)
  }

  override fun onMessageReceived(remoteMessage: RemoteMessage) {
    // Expo skips the foreground handler for data-only messages. Restore the
    // original alert before Expo decides whether the app is in the foreground.
    val extras = remoteMessage.toIntent().extras
    if (extras?.getBoolean(APPROVAL_ALERT) != true) return super.onMessageReceived(remoteMessage)
    extras.remove(APPROVAL_ALERT)
    extras.putString("gcm.n.e", "1")
    super.onMessageReceived(RemoteMessage(extras))
  }
}
