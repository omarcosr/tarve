package dev.tarve;

import android.app.Activity;
import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Color;
import android.graphics.Insets;
import android.hardware.input.InputManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.provider.OpenableColumns;
import android.text.Editable;
import android.util.Log;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;

/**
 * The app's activity: NativeActivity (the runtime's android_main) plus the links and files the
 * system asks the app to open. The launch's VIEW intent (onCreate) and every later one
 * (onNewIntent: the activity is singleTask) go to the runtime as `open` events
 * (native/src/android/open_intent.rs), which become `app.onOpenUrl` / `app.onOpenFiles`. A
 * `content://` document is copied into the app's cache and its path reported.
 * Opens that arrive before the runtime started wait here until it calls {@link #attach}.
 * Content shared to the app (SEND and SEND_MULTIPLE: text, links, images, files), when the app
 * declared share targets, goes the same way as `shareReceived` events, its streams copied into
 * the cache like opened documents.
 * From Android 11 the window draws under the bars and the display cutout, which are
 * transparent, and its insets (system bars, display cutout, keyboard) go to the runtime
 * (native/src/android/insets.rs): the native content rect no longer excludes them.
 * A text field with keyboard hints (inputMode, enterKeyHint…) types through {@link EditorView}
 * (native/src/android/editor.rs).
 * Its starts, resumes, pauses and stops go to the runtime (native/src/android/lifecycle.rs) as `app.lifecycle()`.
 */
public class TarveActivity extends NativeActivity {
    static native void nativeOpen(String[] urls, String[] files, boolean initial);
    static native void nativeLifecycle(int state);
    static native void nativeShared(String type, String text, String subject, String[] files, boolean initial);
    static native void nativeInsets(int[] insets);
    static native void nativeText(String text);
    static native void nativeCompose(int session, String text);
    static native void nativeCommit(int session, String text);
    static native void nativeDelete(int session, int before, int after, boolean codePoints);
    static native void nativeInputDevice(int change, int id);
    static native void nativeNotificationClick(String id);

    /** Listens while a plugin library observes raw input (native/src/android/input_observer.rs). */
    private static InputManager.InputDeviceListener inputDevices;

    /** The view the soft keyboard of a hinted field serves; made the first time one has focus. */
    private EditorView editor;

    private static final Object insetsLock = new Object();
    private static boolean insetsAttached;
    private static int[] insets;

    private static final Object lock = new Object();
    private static boolean attached;
    private static final List<Object[]> pending = new ArrayList<Object[]>();
    /**
     * The activity was resumed in this process. Until then a new intent is the one the process
     * started for: a killed app's activity, restored from Recents, takes its link or share in
     * onNewIntent, and that is the launch's.
     */
    private static boolean resumed;

    /** `app.lifecycle()` states, as nativeLifecycle takes them. */
    private static final int ACTIVE = 0, INACTIVE = 1, BACKGROUND = 2;
    private static final Object lifecycleLock = new Object();
    private static boolean lifecycleAttached;
    /** Not visible until its first start. */
    private static int lifecycle = BACKGROUND;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        drawUnderBars();
        watchInsets();
        // A re-created activity already reported its intent.
        if (state == null) open(getIntent(), true);
    }

    // Each state goes out before NativeActivity's callback, which waits for the runtime's loop:
    // at launch that loop first polls once the app's first view compiled, which so reads `inactive`.
    @Override protected void onStart() {
        lifecycle(INACTIVE);
        super.onStart();
    }

    @Override protected void onResume() {
        lifecycle(ACTIVE);
        super.onResume();
        resumed = true;
    }

    @Override protected void onPause() {
        lifecycle(INACTIVE);
        super.onPause();
    }

    @Override protected void onStop() {
        lifecycle(BACKGROUND);
        super.onStop();
    }

    private static void lifecycle(int now) {
        synchronized (lifecycleLock) {
            if (lifecycle == now) return;
            lifecycle = now;
            if (lifecycleAttached) sendLifecycle();
        }
    }

    /** Called by the runtime once `nativeLifecycle` is registered: the state now, then each change. */
    static void attachLifecycle() {
        synchronized (lifecycleLock) {
            lifecycleAttached = true;
            sendLifecycle();
        }
    }

    private static void sendLifecycle() {
        try { nativeLifecycle(lifecycle); } catch (UnsatisfiedLinkError ignored) { }
    }

    /** `pickMedia`: the picker's grants belong to this activity, so they last while the app runs. */
    @Override protected void onActivityResult(int request, int result, Intent data) {
        if (request == TarveMediaPicker.REQUEST) TarveMediaPicker.result(result, data);
        else super.onActivityResult(request, result, data);
    }

    /**
     * Text a soft keyboard commits at once (its clipboard paste, a suggestion, a glide-typed word)
     * comes as one ACTION_MULTIPLE event whose characters only Java can read; the native input
     * queue passes it on unhandled (vendor/android-activity) and it is typed into the focused field.
     */
    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getAction() == KeyEvent.ACTION_MULTIPLE && event.getKeyCode() == KeyEvent.KEYCODE_UNKNOWN) {
            String text = event.getCharacters();
            if (text != null && !text.isEmpty()) {
                try {
                    nativeText(text);
                    return true;
                } catch (UnsatisfiedLinkError ignored) { }
            }
        }
        return super.dispatchKeyEvent(event);
    }

    /**
     * NativeActivity's onDestroy waits for android_main to return, and the runtime's event loop
     * never does while the app runs (winit has one per process). A destroy the app did not ask for
     * (a relaunch for a change the manifest cannot claim: an overlay, a new install or a theme
     * changing the asset paths) would block this thread for good, an ANR. The app restarts in a
     * fresh process instead, as a re-created activity does (native/src/android.rs restart_process);
     * a finishing activity (the app closed, its task removed) just ends the process.
     */
    @Override protected void onDestroy() {
        if (!isFinishing()) {
            Intent launch = getPackageManager().getLaunchIntentForPackage(getPackageName());
            if (launch != null) startActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK));
            Log.w("tarve", "activity destroyed while the app runs; restarting");
        }
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        open(intent, !resumed);
    }

    private void open(Intent intent, final boolean initial) {
        if (intent == null) return;
        if (Intent.ACTION_SEND.equals(intent.getAction()) || Intent.ACTION_SEND_MULTIPLE.equals(intent.getAction())) {
            if (shareTarget(intent)) shared(intent, initial);
            else Log.w("tarve", "ignored a share of " + intent.getType() + ": package.json tarve.android.shareTargets does not take it");
            return;
        }
        if (!Intent.ACTION_VIEW.equals(intent.getAction())) return;
        final Uri uri = intent.getData();
        if (uri == null) return;
        String scheme = uri.getScheme() == null ? "" : uri.getScheme().toLowerCase();
        if (!"content".equals(scheme) && !"file".equals(scheme)) {
            deliver(new String[] { uri.toString() }, new String[0], initial);
            return;
        }
        final Context context = getApplicationContext();
        // Off the UI thread: a document can be large.
        new Thread(new Runnable() {
            @Override public void run() {
                try {
                    deliver(new String[0], new String[] { copyIn(context, uri) }, initial);
                } catch (Exception error) {
                    Log.w("tarve", "could not open " + uri + ": " + error);
                }
            }
        }, "tarve-open").start();
    }

    /**
     * Whether the app declared a share target (package.json `shareTargets`) for the share's
     * action and type: the activity is exported, so an explicit intent reaches it without
     * matching any filter.
     */
    private boolean shareTarget(Intent intent) {
        if (intent.getType() == null) return false;
        Intent probe = new Intent(intent.getAction()).setType(intent.getType()).setPackage(getPackageName());
        return !getPackageManager().queryIntentActivities(probe, 0).isEmpty();
    }

    /** What another app shared: its text and subject, and each stream copied into the cache (off the UI thread). */
    @SuppressWarnings("deprecation")
    private void shared(Intent intent, final boolean initial) {
        final String type = intent.getType() == null ? "" : intent.getType();
        CharSequence text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
        final String body = text == null ? null : text.toString();
        final String subject = intent.getStringExtra(Intent.EXTRA_SUBJECT);
        final List<Uri> streams = new ArrayList<Uri>();
        if (Intent.ACTION_SEND_MULTIPLE.equals(intent.getAction())) {
            ArrayList<Uri> list = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (list != null) streams.addAll(list);
        } else {
            Uri stream = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            if (stream != null) streams.add(stream);
        }
        // Some apps put the streams only in the clip data.
        if (streams.isEmpty() && intent.getClipData() != null) {
            for (int i = 0; i < intent.getClipData().getItemCount(); i++) {
                Uri uri = intent.getClipData().getItemAt(i).getUri();
                if (uri != null) streams.add(uri);
            }
        }
        final Context context = getApplicationContext();
        new Thread(new Runnable() {
            @Override public void run() {
                List<String> files = new ArrayList<String>();
                for (Uri uri : streams) {
                    try {
                        files.add(copyIn(context, uri));
                    } catch (Exception error) {
                        Log.w("tarve", "could not read shared " + uri + ": " + error);
                    }
                }
                if (body == null && subject == null && files.isEmpty()) return;
                deliverShared(type, body, subject, files.toArray(new String[0]), initial);
            }
        }, "tarve-shared").start();
    }

    private static void deliver(String[] urls, String[] files, boolean initial) {
        synchronized (lock) {
            if (!attached) {
                pending.add(new Object[] { urls, files, initial });
                return;
            }
        }
        try { nativeOpen(urls, files, initial); } catch (UnsatisfiedLinkError ignored) { }
    }

    private static void deliverShared(String type, String text, String subject, String[] files, boolean initial) {
        synchronized (lock) {
            if (!attached) {
                pending.add(new Object[] { type, text, subject, files, initial });
                return;
            }
        }
        try { nativeShared(type, text, subject, files, initial); } catch (UnsatisfiedLinkError ignored) { }
    }

    /** A notification tap no runtime listened for (TarveNotificationOpen, in this process): reported as `notificationClick` once the runtime attached. */
    static void deliverClick(String id) {
        synchronized (lock) {
            if (!attached) {
                pending.add(new Object[] { id });
                return;
            }
        }
        try { nativeNotificationClick(id); } catch (UnsatisfiedLinkError ignored) { }
    }

    /** Called by the runtime once `nativeOpen`, `nativeShared` and `nativeNotificationClick` are registered and the app can take events. */
    static void attach() {
        List<Object[]> queued;
        synchronized (lock) {
            attached = true;
            queued = new ArrayList<Object[]>(pending);
            pending.clear();
        }
        for (Object[] open : queued) {
            if (open.length == 1) nativeNotificationClick((String) open[0]);
            else if (open.length == 3) nativeOpen((String[]) open[0], (String[]) open[1], (Boolean) open[2]);
            else nativeShared((String) open[0], (String) open[1], (String) open[2], (String[]) open[3], (Boolean) open[4]);
        }
    }

    /**
     * Called by the runtime when a plugin library starts (`watch`) or stops observing raw input:
     * each input device present is reported as added (1), then every one added, removed (2) or
     * changed (3), on the UI thread.
     */
    static void watchInputDevices(final Activity activity, final boolean watch) {
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                InputManager manager = (InputManager) activity.getSystemService(INPUT_SERVICE);
                if (watch && inputDevices == null) {
                    inputDevices = new InputManager.InputDeviceListener() {
                        @Override public void onInputDeviceAdded(int id) { nativeInputDevice(1, id); }
                        @Override public void onInputDeviceRemoved(int id) { nativeInputDevice(2, id); }
                        @Override public void onInputDeviceChanged(int id) { nativeInputDevice(3, id); }
                    };
                    manager.registerInputDeviceListener(inputDevices, null);
                    for (int id : manager.getInputDeviceIds()) nativeInputDevice(1, id);
                } else if (!watch && inputDevices != null) {
                    manager.unregisterInputDeviceListener(inputDevices);
                    inputDevices = null;
                }
            }
        });
    }

    /** Before API 30 the content rect already excludes the bars and the keyboard (no edge-to-edge). */
    private void watchInsets() {
        if (Build.VERSION.SDK_INT < 30) return;
        getWindow().getDecorView().setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
            @Override public WindowInsets onApplyWindowInsets(View view, WindowInsets windowInsets) {
                Insets bars = windowInsets.getInsets(WindowInsets.Type.systemBars());
                Insets cutout = windowInsets.getInsets(WindowInsets.Type.displayCutout());
                Insets ime = windowInsets.getInsets(WindowInsets.Type.ime());
                synchronized (insetsLock) {
                    insets = new int[] {
                        bars.left, bars.top, bars.right, bars.bottom,
                        cutout.left, cutout.top, cutout.right, cutout.bottom,
                        ime.left, ime.top, ime.right, ime.bottom,
                    };
                    if (insetsAttached) sendInsets();
                }
                return view.onApplyWindowInsets(windowInsets);
            }
        });
    }

    /**
     * From Android 11 the window draws under transparent bars and into the display cutout, as
     * Android 15 has every app targeting API 35 do: the app's background shows behind the bars,
     * so icons that follow it read, and the runtime lays out inside the insets it hears.
     */
    private void drawUnderBars() {
        if (Build.VERSION.SDK_INT < 30) return;
        Window window = getWindow();
        window.setDecorFitsSystemWindows(false);
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        WindowManager.LayoutParams attributes = window.getAttributes();
        attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        window.setAttributes(attributes);
    }

    /**
     * `setSystemBars({ edgeToEdge: true })`: from Android 11 the window already draws under the
     * bars and the cutout ({@link #drawUnderBars}). False before, whose insets this activity
     * does not read.
     */
    static boolean edgeToEdge(Activity activity) {
        return Build.VERSION.SDK_INT >= 30;
    }

    /** Called by the runtime once `nativeInsets` is registered: the insets so far, then every change. */
    static void attachInsets() {
        synchronized (insetsLock) {
            insetsAttached = true;
            sendInsets();
        }
    }

    private static void sendInsets() {
        if (insets == null) return;
        try { nativeInsets(insets); } catch (UnsatisfiedLinkError ignored) { }
    }

    /**
     * Called by the runtime when a field with keyboard hints takes focus (or its hints change):
     * the soft keyboard serves {@link EditorView}, whose EditorInfo carries `inputType` and
     * `imeOptions`, through a connection of `session`. Fields without hints keep
     * NativeActivity's own keyboard (winit's).
     */
    void showEditor(final int inputType, final int imeOptions, final int session) {
        runOnUiThread(new Runnable() {
            @Override public void run() {
                if (editor == null) {
                    editor = new EditorView(TarveActivity.this);
                    addContentView(editor, new ViewGroup.LayoutParams(1, 1));
                }
                editor.inputType = inputType;
                editor.imeOptions = imeOptions;
                editor.session = session;
                editor.requestFocus();
                InputMethodManager input = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
                input.restartInput(editor);
                input.showSoftInput(editor, 0);
            }
        });
    }

    /**
     * Called by the runtime when another field with the same hints takes focus, or the native
     * side dropped the composition (a press in the field, an edit or selection by the app): the
     * connection lets go of its composition and the keyboard restarts on a new, empty one of
     * `session`. Whatever the old one still sends carries the old session, which the runtime
     * drops.
     */
    void resetEditor(final int session) {
        runOnUiThread(new Runnable() {
            @Override public void run() {
                if (editor == null) return;
                editor.session = session;
                if (editor.connection != null) editor.connection.clear();
                InputMethodManager input = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
                input.restartInput(editor);
            }
        });
    }

    /**
     * Called by the runtime when the hinted field loses focus (`keyboard`: the next field takes
     * the native keyboard) or asks for none (`inputMode="none"`): focus goes back to the native
     * content view, whose keyboard is shown or hidden.
     */
    void hideEditor(final boolean keyboard) {
        runOnUiThread(new Runnable() {
            @Override public void run() {
                View content = ((ViewGroup) findViewById(android.R.id.content)).getChildAt(0);
                if (content == null) return;
                content.requestFocus();
                InputMethodManager input = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
                if (keyboard) input.showSoftInput(content, 0);
                else input.hideSoftInputFromWindow(content.getWindowToken(), 0);
            }
        });
    }

    /** A view that only takes the soft keyboard of a hinted field: it draws nothing and takes no touch (the native input queue does). */
    static final class EditorView extends View {
        int inputType = EditorInfo.TYPE_CLASS_TEXT;
        int imeOptions;
        /** The session the next connection carries (native/src/editor_session.rs). */
        int session;
        EditorConnection connection;

        EditorView(TarveActivity activity) {
            super(activity);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override public boolean onCheckIsTextEditor() { return true; }

        @Override public InputConnection onCreateInputConnection(EditorInfo info) {
            info.inputType = inputType;
            info.imeOptions = imeOptions;
            connection = new EditorConnection(this, session);
            return connection;
        }
    }

    /**
     * The keyboard's edits, in the native field, tagged with the connection's session: a
     * composition is the field's IME preedit, a commit types it and a delete removes exactly the
     * text it names around the caret. The connection keeps no text (BaseInputConnection's dummy
     * mode); the Enter action comes as a key event, as from a keyboard without hints.
     */
    static final class EditorConnection extends BaseInputConnection {
        private final int session;

        EditorConnection(View view, int session) {
            super(view, false);
            this.session = session;
        }

        /** Drops the composition it holds, so closing it commits nothing. */
        void clear() {
            Editable content = getEditable();
            if (content == null) return;
            removeComposingSpans(content);
            content.clear();
        }

        @Override public boolean setComposingText(CharSequence text, int newCursorPosition) {
            super.setComposingText(text, newCursorPosition);
            try { nativeCompose(session, text.toString()); } catch (UnsatisfiedLinkError ignored) { }
            return true;
        }

        @Override public boolean commitText(CharSequence text, int newCursorPosition) {
            Editable content = getEditable();
            if (content != null) content.clear();
            String typed = text.toString();
            if ("\n".equals(typed)) {
                key(KeyEvent.KEYCODE_ENTER);
                return true;
            }
            try { nativeCommit(session, typed); } catch (UnsatisfiedLinkError ignored) { }
            return true;
        }

        @Override public boolean finishComposingText() {
            Editable content = getEditable();
            String composed = content == null ? "" : content.toString();
            if (content != null) content.clear();
            if (!composed.isEmpty()) {
                try { nativeCommit(session, composed); } catch (UnsatisfiedLinkError ignored) { }
            }
            return true;
        }

        @Override public boolean deleteSurroundingText(int beforeLength, int afterLength) {
            try { nativeDelete(session, beforeLength, afterLength, false); } catch (UnsatisfiedLinkError ignored) { }
            return true;
        }

        @Override public boolean deleteSurroundingTextInCodePoints(int beforeLength, int afterLength) {
            try { nativeDelete(session, beforeLength, afterLength, true); } catch (UnsatisfiedLinkError ignored) { }
            return true;
        }

        private void key(int code) {
            long now = SystemClock.uptimeMillis();
            int flags = KeyEvent.FLAG_SOFT_KEYBOARD | KeyEvent.FLAG_KEEP_TOUCH_MODE;
            sendKeyEvent(new KeyEvent(now, now, KeyEvent.ACTION_DOWN, code, 0, 0, -1, 0, flags));
            sendKeyEvent(new KeyEvent(now, now, KeyEvent.ACTION_UP, code, 0, 0, -1, 0, flags));
        }
    }

    /**
     * A `content://` document's bytes in the app's cache (`opened/<hash>/<display name>`), as a
     * path the app can read. A `file://` one is refused: its path could name the app's own
     * private files, and no app can hand out a file:// URI since Android 7.
     */
    static String copyIn(Context context, Uri uri) throws Exception {
        if (!"content".equals(uri.getScheme())) throw new java.io.IOException("only content:// documents are taken, not " + uri.getScheme() + "://");
        File directory = new File(context.getCacheDir(), "opened/" + Integer.toHexString(uri.toString().hashCode()));
        directory.mkdirs();
        String name = displayName(context, uri);
        File file = new File(directory, name == null || name.isEmpty() ? "document" : name.replace('/', '_'));
        InputStream in = context.getContentResolver().openInputStream(uri);
        if (in == null) throw new java.io.IOException("no content");
        OutputStream out = new FileOutputStream(file);
        try {
            byte[] buffer = new byte[64 * 1024];
            for (int read; (read = in.read(buffer)) > 0; ) out.write(buffer, 0, read);
        } finally {
            in.close();
            out.close();
        }
        return file.getAbsolutePath();
    }

    private static String displayName(Context context, Uri uri) {
        try {
            Cursor cursor = context.getContentResolver().query(uri, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null);
            if (cursor == null) return uri.getLastPathSegment();
            try { return cursor.moveToFirst() ? cursor.getString(0) : uri.getLastPathSegment(); } finally { cursor.close(); }
        } catch (Exception error) {
            return uri.getLastPathSegment();
        }
    }
}
