package dev.tarve;

import android.app.Activity;
import android.os.Build;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;

/**
 * The status and navigation bar icons follow the app's background: dark icons over a light
 * window, light ones over a dark window ({@link #setIcons}): on every API the activity's surface
 * spans the window, so the app's background is behind the bars. `setSystemBars` shows or hides the bars ({@link #apply}) and
 * `lockOrientation` sets the requested orientation ({@link #orientation})
 * (native/src/android/system_ui.rs, system_bars.rs).
 */
public final class TarveSystemBars {
    private TarveSystemBars() {}

    /** Whether hidden bars come back only for a moment on a swipe (immersive sticky); touched on the UI thread. */
    private static boolean sticky;
    /** Before API 30 the hidden bars are view flags, kept here so each call changes only its part. */
    private static boolean statusHidden, navigationHidden, watching;

    /**
     * `status`/`navigation`: -1 unchanged, 0 hide, 1 show. `behavior`: -1 unchanged, 0 a swipe
     * brings hidden bars back (a tap reaches the app), 1 immersive sticky (a swipe shows them
     * over the app for a moment).
     */
    public static void apply(final Activity activity, final int status, final int navigation, final int behavior) {
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                Window window = activity.getWindow();
                if (window == null) return;
                if (behavior >= 0) sticky = behavior == 1;
                if (Build.VERSION.SDK_INT >= 30) {
                    WindowInsetsController controller = window.getInsetsController();
                    if (controller == null) return;
                    int show = 0, hide = 0;
                    if (status == 1) show |= WindowInsets.Type.statusBars();
                    if (status == 0) hide |= WindowInsets.Type.statusBars();
                    if (navigation == 1) show |= WindowInsets.Type.navigationBars();
                    if (navigation == 0) hide |= WindowInsets.Type.navigationBars();
                    // Android 11's own default brings hidden bars back on any touch, and eats it.
                    if (behavior >= 0 || hide != 0) {
                        controller.setSystemBarsBehavior(sticky
                            ? WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                            : WindowInsetsController.BEHAVIOR_DEFAULT);
                    }
                    if (show != 0) controller.show(show);
                    if (hide != 0) controller.hide(hide);
                    return;
                }
                if (status >= 0) statusHidden = status == 0;
                if (navigation >= 0) navigationHidden = navigation == 0;
                View decor = window.getDecorView();
                if (!watching) {
                    watching = true;
                    // A swipe that brings the bars back clears their flags: later calls keep them shown.
                    decor.setOnSystemUiVisibilityChangeListener(new View.OnSystemUiVisibilityChangeListener() {
                        @Override public void onSystemUiVisibilityChange(int visibility) {
                            statusHidden = (visibility & View.SYSTEM_UI_FLAG_FULLSCREEN) != 0;
                            navigationHidden = (visibility & View.SYSTEM_UI_FLAG_HIDE_NAVIGATION) != 0;
                        }
                    });
                }
                int flags = decor.getSystemUiVisibility() & ~(View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_IMMERSIVE | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
                if (statusHidden) flags |= View.SYSTEM_UI_FLAG_FULLSCREEN;
                if (navigationHidden) flags |= View.SYSTEM_UI_FLAG_HIDE_NAVIGATION;
                // Without IMMERSIVE a hidden navigation bar comes back on any touch, and eats it.
                if (statusHidden || navigationHidden) flags |= sticky ? View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY : View.SYSTEM_UI_FLAG_IMMERSIVE;
                decor.setSystemUiVisibility(flags);
            }
        });
    }

    /** `ActivityInfo.SCREEN_ORIENTATION_*`; -1 (unspecified) lets the device and the user decide again. */
    public static void orientation(final Activity activity, final int orientation) {
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                activity.setRequestedOrientation(orientation);
            }
        });
    }

    /** Light bars (dark icons) or dark ones (light icons) (native/src/device/mobile.rs `system_bar_look`). */
    public static void setIcons(final Activity activity, final boolean light) {
        activity.runOnUiThread(new Runnable() {
            @Override public void run() {
                Window window = activity.getWindow();
                if (window == null) return;
                if (Build.VERSION.SDK_INT >= 30) {
                    WindowInsetsController controller = window.getInsetsController();
                    if (controller == null) return;
                    int mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                    controller.setSystemBarsAppearance(light ? mask : 0, mask);
                    return;
                }
                View decor = window.getDecorView();
                int flags = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                int current = decor.getSystemUiVisibility();
                decor.setSystemUiVisibility(light ? current | flags : current & ~flags);
            }
        });
    }
}
