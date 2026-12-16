package dev.tarve;

import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Insets;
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
import android.view.WindowInsets;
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
 * `content://` or `file://` document is copied into the app's cache and its path reported.
 * Opens that arrive before the runtime started wait here until it calls {@link #attach}.
 * The window's insets (system bars, display cutout, keyboard) go to the runtime too
 * (native/src/android/insets.rs): edge-to-edge, the native content rect no longer excludes them.
 * A text field with keyboard hints (inputMode, enterKeyHint…) types through {@link EditorView}
 * (native/src/android/editor.rs).
 */
public class TarveActivity extends NativeActivity {
    static native void nativeOpen(String[] urls, String[] files, boolean initial);
    static native void nativeInsets(int left, int top, int right, int bottom);
    static native void nativeText(String text);
    static native void nativeCompose(int session, String text);
    static native void nativeCommit(int session, String text);
    static native void nativeDelete(int session, int before, int after, boolean codePoints);

    /** The view the soft keyboard of a hinted field serves; made the first time one has focus. */
    private EditorView editor;

    private static final Object insetsLock = new Object();
    private static boolean insetsAttached;
    private static int[] insets;

    private static final Object lock = new Object();
    private static boolean attached;
    private static final List<Object[]> pending = new ArrayList<Object[]>();

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        watchInsets();
        // A re-created activity already reported its intent.
        if (state == null) open(getIntent(), true);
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
        open(intent, false);
    }

    private void open(Intent intent, final boolean initial) {
        if (intent == null || !Intent.ACTION_VIEW.equals(intent.getAction())) return;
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

    private static void deliver(String[] urls, String[] files, boolean initial) {
        synchronized (lock) {
            if (!attached) {
                pending.add(new Object[] { urls, files, initial });
                return;
            }
        }
        try { nativeOpen(urls, files, initial); } catch (UnsatisfiedLinkError ignored) { }
    }

    /** Called by the runtime once `nativeOpen` is registered and the app can take events. */
    static void attach() {
        List<Object[]> queued;
        synchronized (lock) {
            attached = true;
            queued = new ArrayList<Object[]>(pending);
            pending.clear();
        }
        for (Object[] open : queued) nativeOpen((String[]) open[0], (String[]) open[1], (Boolean) open[2]);
    }

    /** Before API 30 the content rect already excludes the bars and the keyboard (no edge-to-edge). */
    private void watchInsets() {
        if (Build.VERSION.SDK_INT < 30) return;
        getWindow().getDecorView().setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
            @Override public WindowInsets onApplyWindowInsets(View view, WindowInsets windowInsets) {
                Insets covered = windowInsets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                synchronized (insetsLock) {
                    insets = new int[] { covered.left, covered.top, covered.right, covered.bottom };
                    if (insetsAttached) sendInsets();
                }
                return view.onApplyWindowInsets(windowInsets);
            }
        });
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
        try { nativeInsets(insets[0], insets[1], insets[2], insets[3]); } catch (UnsatisfiedLinkError ignored) { }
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

    /** A document's bytes in the app's cache (`opened/<hash>/<display name>`), as a path the app can read. */
    static String copyIn(Context context, Uri uri) throws Exception {
        if ("file".equals(uri.getScheme()) && uri.getPath() != null && new File(uri.getPath()).canRead()) return uri.getPath();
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
