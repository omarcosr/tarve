package dev.tarve.push;

import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.util.AtomicFile;
import android.util.Log;
import com.google.android.gms.common.ConnectionResult;
import com.google.android.gms.common.GoogleApiAvailability;
import com.google.android.gms.tasks.OnCompleteListener;
import com.google.android.gms.tasks.Task;
import com.google.firebase.FirebaseApp;
import com.google.firebase.FirebaseOptions;
import com.google.firebase.messaging.FirebaseMessaging;
import com.google.firebase.messaging.RemoteMessage;
import dev.tarve.TarveNotifications;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The Android side of @tarve/plugin-push: Firebase Cloud Messaging for the plugin's native
 * library (plugins/push/native/src/fcm.rs), which calls {@link #support}, {@link #start},
 * {@link #command} and {@link #stop}, and takes events through {@link #nativeEvent} (JSON, as
 * the plugin's JavaScript reads them: src/transport.ts).
 *
 * Every message FCM delivers comes through {@link #handle} (TarvePushService; in a debuggable
 * build also TarvePushDebugReceiver). With the app's JavaScript running it goes there; without
 * it (the process was started for the message) it is kept for the next start and, when it
 * carries a title, shown through Tarve's notifications with id "push:<message id>": a tap opens
 * the app, which asks for the kept message ({@link #command} "opened").
 *
 * What it keeps across processes (the Firebase app, a new token and messages waiting for the
 * JavaScript, the messages of the notifications it showed) is one JSON file in the app's
 * no_backup directory: Android's backups and device transfers leave it out, so a restored app
 * gets no token or message of another device.
 */
public final class TarvePush {
    /** Hands an event to the app's JavaScript; false when it is not running (nothing took it). */
    static native boolean nativeEvent(String json);

    private static final String TAG = "tarve-push";
    private static final String STORE = "tarve-push.json";
    private static final int KEPT = 100;
    /**
     * Guards `started` and the store: a delivery deciding between the JavaScript and the store,
     * the JavaScript's start taking what was stored, and a tap's lookup each hold it throughout.
     */
    private static final Object lock = new Object();
    private static Context context;
    private static boolean started;
    /** The last message ids seen: a message delivered twice is handled once. */
    private static final List<String> recent = new ArrayList<String>();

    private TarvePush() { }

    /** At process start (TarvePushInit): loads the native library, which keeps the VM, and the Firebase app last registered. */
    static void init(Context appContext) {
        synchronized (lock) {
            if (context != null) return;
            context = appContext.getApplicationContext();
        }
        System.loadLibrary("tarve_plugin_push");
        JSONObject saved;
        synchronized (lock) { saved = load().optJSONObject("firebase"); }
        if (saved != null) {
            try { firebase(saved); } catch (Exception error) { Log.w(TAG, "could not restore the Firebase app: " + error); }
        }
    }

    /** Whether FCM can work here: it needs Google Play services. */
    static String support() {
        try {
            if (context == null) return unsupported("the plugin's Android part did not start (TarvePushInit is missing from the manifest)");
            int status = GoogleApiAvailability.getInstance().isGooglePlayServicesAvailable(context);
            if (status != ConnectionResult.SUCCESS) {
                return unsupported("Firebase Cloud Messaging needs Google Play services, which this device does not have ready ("
                    + GoogleApiAvailability.getInstance().getErrorString(status) + ")");
            }
            return new JSONObject().put("supported", true).put("service", "fcm").toString();
        } catch (JSONException error) {
            throw new IllegalStateException(error);
        }
    }

    private static String unsupported(String reason) throws JSONException {
        return new JSONObject().put("supported", false).put("reason", reason).toString();
    }

    /** The app's JavaScript listens: what was kept for it comes first. */
    static void start() {
        synchronized (lock) {
            started = true;
            JSONObject state = load();
            String token = state.optString("token", null);
            JSONArray queue = state.optJSONArray("queue");
            if (token == null && queue == null) return;
            state.remove("token");
            state.remove("queue");
            save(state);
            if (token != null) emit(event("token").putOpt("token", token));
            for (int i = 0; queue != null && i < queue.length(); i++) {
                JSONObject message = queue.optJSONObject(i);
                if (message != null) emit(event("message").putOpt("message", message).putOpt("queued", true));
            }
        }
    }

    static void stop() {
        synchronized (lock) { started = false; }
    }

    /** `{ op: "register" | "unregister" | "opened", ... }` from the plugin (src/transport.ts TransportCommand). */
    static void command(String json) {
        final JSONObject command;
        try { command = new JSONObject(json); } catch (JSONException error) { throw new IllegalArgumentException(error); }
        final int seq = command.optInt("seq");
        String op = command.optString("op");
        if ("register".equals(op)) {
            try {
                JSONObject chosen = client(command.getJSONObject("firebase"));
                firebase(chosen);
                synchronized (lock) {
                    JSONObject state = load();
                    put(state, "firebase", chosen);
                    save(state);
                }
                FirebaseMessaging messaging = FirebaseMessaging.getInstance();
                messaging.setAutoInitEnabled(true);
                messaging.getToken().addOnCompleteListener(new OnCompleteListener<String>() {
                    @Override public void onComplete(Task<String> task) {
                        if (task.isSuccessful() && task.getResult() != null) emit(event("registered").putOpt("seq", seq).putOpt("token", task.getResult()));
                        else failed(seq, task.getException());
                    }
                });
            } catch (Exception error) {
                failed(seq, error);
            }
        } else if ("unregister".equals(op)) {
            if (FirebaseApp.getApps(context).isEmpty()) {
                emit(event("unregistered").putOpt("seq", seq));
                return;
            }
            FirebaseMessaging messaging = FirebaseMessaging.getInstance();
            messaging.setAutoInitEnabled(false);
            messaging.deleteToken().addOnCompleteListener(new OnCompleteListener<Void>() {
                @Override public void onComplete(Task<Void> task) {
                    if (task.isSuccessful()) emit(event("unregistered").putOpt("seq", seq));
                    else failed(seq, task.getException());
                }
            });
        } else if ("opened".equals(op)) {
            String id = command.optString("id");
            Object message;
            synchronized (lock) {
                JSONObject state = load();
                JSONObject shown = state.optJSONObject("shown");
                message = shown == null ? null : shown.remove(id);
                if (message != null) save(state);
            }
            emit(event("opened").putOpt("id", id).putOpt("message", message));
        } else {
            throw new IllegalArgumentException("unknown push command " + op);
        }
    }

    /** The google-services.json client of this app's package (or the single one given). */
    private static JSONObject client(JSONObject firebase) throws JSONException {
        JSONArray clients = firebase.getJSONArray("clients");
        JSONObject chosen = null;
        for (int i = 0; i < clients.length(); i++) {
            JSONObject client = clients.getJSONObject(i);
            String name = client.optString("packageName", "");
            if (name.equals(context.getPackageName()) || (name.isEmpty() && chosen == null)) chosen = client;
        }
        if (chosen == null) throw new IllegalArgumentException("google-services.json has no Android app for " + context.getPackageName());
        return new JSONObject().put("projectId", firebase.getString("projectId")).put("senderId", firebase.getString("senderId"))
            .put("appId", chosen.getString("appId")).put("apiKey", chosen.getString("apiKey"));
    }

    /** The default Firebase app with these options, made again when they changed. */
    private static void firebase(JSONObject options) throws JSONException {
        FirebaseOptions wanted = new FirebaseOptions.Builder()
            .setProjectId(options.getString("projectId"))
            .setGcmSenderId(options.getString("senderId"))
            .setApplicationId(options.getString("appId"))
            .setApiKey(options.getString("apiKey"))
            .build();
        for (FirebaseApp app : FirebaseApp.getApps(context)) {
            if (!FirebaseApp.DEFAULT_APP_NAME.equals(app.getName())) continue;
            if (app.getOptions().equals(wanted)) return;
            app.delete();
        }
        FirebaseApp.initializeApp(context, wanted);
    }

    /** FCM's intent for a message (com.google.android.c2dm.intent.RECEIVE), or a new token. */
    static void handle(Context from, Intent intent) {
        init(from);
        if ("com.google.firebase.messaging.NEW_TOKEN".equals(intent.getAction())) {
            String token = intent.getStringExtra("token");
            if (token == null) return;
            synchronized (lock) {
                if (emit(event("token").putOpt("token", token))) return;
                JSONObject state = load();
                put(state, "token", token);
                save(state);
            }
            return;
        }
        RemoteMessage remote = new RemoteMessage(intent.getExtras());
        String id = remote.getMessageId() != null ? remote.getMessageId() : UUID.randomUUID().toString();
        synchronized (recent) {
            if (recent.contains(id)) return;
            recent.add(id);
            if (recent.size() > 32) recent.remove(0);
        }
        JSONObject message = message(id, remote);
        String[] text = title(remote);
        synchronized (lock) {
            if (emit(event("message").putOpt("message", message))) return;
            // The app's JavaScript is not running: kept for its next start, shown when it has a title.
            JSONObject state = load();
            JSONArray queue = state.optJSONArray("queue");
            if (queue == null) queue = new JSONArray();
            queue.put(message);
            while (queue.length() > KEPT) queue.remove(0);
            put(state, "queue", queue);
            if (text != null) {
                JSONObject shown = state.optJSONObject("shown");
                if (shown == null) shown = new JSONObject();
                shown.remove(id);
                while (shown.length() >= KEPT) shown.remove(shown.keys().next());
                put(shown, id, message);
                put(state, "shown", shown);
            }
            save(state);
        }
        if (text != null) TarveNotifications.post(context, "push:" + id, text[0], text[1]);
    }

    /** The message's title and body: FCM's notification, else the `title`/`body` data keys; null without a title. */
    private static String[] title(RemoteMessage remote) {
        RemoteMessage.Notification notification = remote.getNotification();
        if (notification != null && notification.getTitle() != null && !notification.getTitle().isEmpty()) {
            return new String[] { notification.getTitle(), notification.getBody() == null ? "" : notification.getBody() };
        }
        String title = remote.getData().get("title");
        if (title == null || title.isEmpty()) return null;
        String body = remote.getData().get("body");
        return new String[] { title, body == null ? "" : body };
    }

    private static JSONObject message(String id, RemoteMessage remote) {
        JSONObject message = new JSONObject();
        JSONObject data = new JSONObject();
        for (Map.Entry<String, String> entry : remote.getData().entrySet()) put(data, entry.getKey(), entry.getValue());
        put(message, "id", id);
        put(message, "data", data);
        RemoteMessage.Notification notification = remote.getNotification();
        if (notification != null) {
            JSONObject texts = new JSONObject();
            put(texts, "title", notification.getTitle());
            put(texts, "body", notification.getBody());
            put(message, "notification", texts);
        }
        put(message, "from", remote.getFrom());
        if (remote.getSentTime() > 0) put(message, "sentAt", remote.getSentTime());
        return message;
    }

    private static void failed(int seq, Exception error) {
        String message = error == null ? "unknown error" : error.getMessage() != null ? error.getMessage() : error.toString();
        Log.w(TAG, "push command " + seq + " failed: " + message);
        emit(event("error").putOpt("seq", seq).putOpt("message", message));
    }

    /** Whether the app's JavaScript took it. */
    private static boolean emit(Event event) {
        synchronized (lock) {
            if (!started) return false;
        }
        try {
            return nativeEvent(event.json.toString());
        } catch (UnsatisfiedLinkError error) {
            return false;
        }
    }

    private static AtomicFile store() {
        return new AtomicFile(new File(context.getNoBackupFilesDir(), STORE));
    }

    /** The stored state; called with {@link #lock} held. */
    private static JSONObject load() {
        try {
            return new JSONObject(new String(store().readFully(), StandardCharsets.UTF_8));
        } catch (FileNotFoundException none) {
            return new JSONObject();
        } catch (Exception error) {
            Log.w(TAG, "dropped an unreadable store: " + error);
            return new JSONObject();
        }
    }

    /** Replaces the stored state at once (a crash leaves the old or the new one); called with {@link #lock} held. */
    private static void save(JSONObject state) {
        AtomicFile file = store();
        FileOutputStream out = null;
        try {
            out = file.startWrite();
            out.write(state.toString().getBytes(StandardCharsets.UTF_8));
            file.finishWrite(out);
        } catch (Exception error) {
            if (out != null) file.failWrite(out);
            Log.w(TAG, "could not write the store: " + error);
        }
    }

    static boolean debuggable(Context context) {
        return (context.getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0;
    }

    private static void put(JSONObject object, String key, Object value) {
        try { object.putOpt(key, value); } catch (JSONException error) { throw new IllegalArgumentException(error); }
    }

    private static Event event(String type) {
        Event event = new Event();
        put(event.json, "type", type);
        return event;
    }

    /** A JSON event built in a chain. */
    private static final class Event {
        final JSONObject json = new JSONObject();
        Event putOpt(String key, Object value) {
            put(json, key, value);
            return this;
        }
    }
}
