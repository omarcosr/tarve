package dev.tarve.push;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.net.Uri;

/**
 * Runs at the start of the app's process, before the app's JavaScript and before any message
 * reaches TarvePushService: loads the plugin's native library (which keeps the Java VM for the
 * calls the JavaScript makes through it) and restores the Firebase app. No data.
 */
public final class TarvePushInit extends ContentProvider {
    @Override public boolean onCreate() {
        TarvePush.init(getContext());
        return true;
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection, String[] selectionArgs, String sortOrder) { return null; }
    @Override public String getType(Uri uri) { return null; }
    @Override public Uri insert(Uri uri, ContentValues values) { return null; }
    @Override public int delete(Uri uri, String selection, String[] selectionArgs) { return 0; }
    @Override public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) { return 0; }
}
