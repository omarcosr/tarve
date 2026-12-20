package dev.tarve.push;

import android.content.Intent;
import com.google.firebase.messaging.FirebaseMessagingService;

/**
 * Where FCM delivers (com.google.firebase.MESSAGING_EVENT, ahead of the SDK's own service):
 * every message and new token goes to {@link TarvePush#handle}, notification messages included,
 * so the SDK never shows one itself and each reaches the app through Tarve's notifications.
 */
public final class TarvePushService extends FirebaseMessagingService {
    @Override public void handleIntent(Intent intent) {
        String action = intent.getAction();
        boolean message = "com.google.android.c2dm.intent.RECEIVE".equals(action) || ACTION_DIRECT_BOOT_REMOTE_INTENT.equals(action);
        String type = intent.getStringExtra("message_type");
        if ("com.google.firebase.messaging.NEW_TOKEN".equals(action) || (message && (type == null || "gcm".equals(type)))) {
            TarvePush.handle(this, intent);
            return;
        }
        // deleted_messages, send_event, send_error: the SDK's callbacks, which the plugin does not use.
        super.handleIntent(intent);
    }
}
