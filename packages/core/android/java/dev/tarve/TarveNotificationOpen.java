package dev.tarve;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/**
 * A notification's tap: reports `notificationClick` to a running app, then brings the app's
 * task forward (or starts it). When no runtime listens yet (the process was started for the
 * tap, or the app never showed a notification in it), TarveActivity holds the click until the
 * runtime attached. Only this activity, which no other app can start, reports clicks.
 */
public final class TarveNotificationOpen extends Activity {
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        String id = getIntent().getStringExtra("id");
        String click = id == null ? "" : id;
        try {
            TarveNotifications.nativeClick(click);
        } catch (UnsatisfiedLinkError notListening) {
            TarveActivity.deliverClick(click);
        }
        // Finished first: the task reset that brings the app forward would finish it again.
        finish();
        Intent launch = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (launch != null) {
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
            startActivity(launch);
        }
    }
}
