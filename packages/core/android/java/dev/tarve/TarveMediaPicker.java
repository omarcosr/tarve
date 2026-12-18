package dev.tarve;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.ext.SdkExtensions;
import android.provider.MediaStore;
import java.util.ArrayList;
import java.util.List;

/**
 * `pickMedia(...)` (native/src/android/media_picker.rs): Android's photo picker
 * (`MediaStore.ACTION_PICK_IMAGES`, Android 13 and the devices that got it as a system update,
 * what androidx PickVisualMedia opens), else the document picker filtered to images and videos.
 * It answers with the `content://` URIs picked (none when canceled). The app's own activity
 * starts the picker and takes its result, so the read grant on each URI is that activity's:
 * the app reads them as files while it runs, and no grant outlives it (none is persisted).
 */
public final class TarveMediaPicker {
    static native void nativeResult(String requestId, String[] uris, String error);

    /** {@link TarveActivity#onActivityResult}'s request code for the picker. */
    static final int REQUEST = 0x7a4e;

    /** The open picker's request (null: none open); only touched on the UI thread. */
    private static String requestId;
    private static int max;

    private TarveMediaPicker() {}

    /** The system photo picker: Android 13, or 11 and 12 with the SDK extension that brought it. */
    private static boolean photoPicker() {
        if (Build.VERSION.SDK_INT >= 33) return true;
        return Build.VERSION.SDK_INT >= 30 && SdkExtensions.getExtensionVersion(Build.VERSION_CODES.R) >= 2;
    }

    /** Starts the picker for `requestId`: `mime` an image or video type (null: both), `max` 0 for no limit. */
    public static void pick(final Activity activity, final String id, final String mime, final boolean multiple, final int limit) {
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                if (requestId != null) {
                    answer(id, new String[0], "The photo picker is already open");
                    return;
                }
                requestId = id;
                max = multiple ? limit : 1;
                try {
                    activity.startActivityForResult(intent(mime, multiple), REQUEST);
                } catch (Exception error) {
                    requestId = null;
                    answer(id, new String[0], "No app can pick photos: " + error.getMessage());
                }
            }
        });
    }

    private static Intent intent(String mime, boolean multiple) {
        Intent intent;
        if (photoPicker()) {
            intent = new Intent(MediaStore.ACTION_PICK_IMAGES);
            if (mime != null) intent.setType(mime);
            int limit = MediaStore.getPickImagesMaxLimit();
            // The picker takes no limit of 1 with EXTRA_PICK_IMAGES_MAX: that is a single pick.
            if (multiple && max != 1) intent.putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, max > 0 ? Math.min(max, limit) : limit);
        } else {
            intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            if (mime != null) intent.setType(mime);
            else {
                intent.setType("*/*");
                intent.putExtra(Intent.EXTRA_MIME_TYPES, new String[] { "image/*", "video/*" });
            }
            if (multiple && max != 1) intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        }
        return intent;
    }

    /**
     * The picker's result, on the UI thread. A process that died while the picker was open has no
     * request waiting: the result is dropped.
     */
    static void result(int result, Intent data) {
        String id = requestId;
        requestId = null;
        if (id == null) return;
        List<String> uris = new ArrayList<String>();
        if (result == Activity.RESULT_OK && data != null) {
            List<Uri> picked = new ArrayList<Uri>();
            if (data.getClipData() != null) for (int i = 0; i < data.getClipData().getItemCount(); i++) picked.add(data.getClipData().getItemAt(i).getUri());
            else if (data.getData() != null) picked.add(data.getData());
            for (Uri uri : picked) {
                if (max > 0 && uris.size() >= max) break;
                uris.add(uri.toString());
            }
        }
        answer(id, uris.toArray(new String[0]), null);
    }

    private static void answer(String id, String[] uris, String error) {
        try {
            nativeResult(id, uris, error);
        } catch (UnsatisfiedLinkError gone) {
            // The runtime that asked is gone: nothing waits for the answer.
        }
    }
}
