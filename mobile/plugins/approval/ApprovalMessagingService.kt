package dev.mooring.mobile

import android.content.Intent
import expo.modules.notifications.service.ExpoFirebaseMessagingService

class ApprovalMessagingService : ExpoFirebaseMessagingService() {
  override fun handleIntent(intent: Intent) {
    // FCM auto-displays background alerts before Expo can attach category actions.
    // Expo also sends the title, message and channel in the data payload. Clear
    // both flags checked by NotificationParams.isNotification so Expo renders it.
    if (intent.getStringExtra("categoryId") == "fiboApproval" &&
      !intent.getStringExtra("message").isNullOrEmpty()
    ) {
      intent.removeExtra("gcm.n.e")
      intent.removeExtra("gcm.notification.e")
    }
    super.handleIntent(intent)
  }
}
