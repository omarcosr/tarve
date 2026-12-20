package dev.tarve.push;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Log;

/**
 * A simulated FCM delivery for tests without a Firebase project: in a debuggable build, a
 * broadcast from adb (which holds DUMP, the receiver's permission; no app does) with the extras
 * FCM puts in its intent goes through the same {@link TarvePush#handle} as a real message.
 *
 *   adb shell am broadcast -n <package>/dev.tarve.push.TarvePushDebugReceiver \
 *     --es google.message_id m1 --es gcm.n.e 1 --es gcm.notification.title Hi --es key value
 *
 * `--es action com.google.firebase.messaging.NEW_TOKEN --es token <t>` simulates a new token.
 * A release build ignores it.
 */
public final class TarvePushDebugReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        if (!TarvePush.debuggable(context)) {
            Log.w("tarve-push", "ignored a simulated push message: the app is not debuggable");
            return;
        }
        String action = intent.getStringExtra("action");
        Intent delivery = new Intent(action != null ? action : "com.google.android.c2dm.intent.RECEIVE");
        if (intent.getExtras() != null) delivery.putExtras(intent.getExtras());
        delivery.removeExtra("action");
        TarvePush.handle(context, delivery);
    }
}
