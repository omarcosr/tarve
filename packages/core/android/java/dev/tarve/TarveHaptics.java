package dev.tarve;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.os.VibratorManager;

/** `vibrate(pattern)` (native/src/android/system_ui.rs): the device's default vibrator plays a waveform. */
public final class TarveHaptics {
    private TarveHaptics() {}

    public static final int VIBRATED = 0;
    public static final int NO_VIBRATOR = 1;
    /** The APK does not declare VIBRATE: the vibrator would throw a SecurityException. */
    public static final int NOT_DECLARED = 2;

    /**
     * Plays `timings` (a pause, then vibrating and pausing in turn, in milliseconds) once; empty
     * stops what plays.
     */
    public static int vibrate(Context context, long[] timings) {
        if (context.checkSelfPermission(Manifest.permission.VIBRATE) != PackageManager.PERMISSION_GRANTED) return NOT_DECLARED;
        Vibrator vibrator;
        if (Build.VERSION.SDK_INT >= 31) {
            VibratorManager manager = (VibratorManager) context.getSystemService(Context.VIBRATOR_MANAGER_SERVICE);
            vibrator = manager == null ? null : manager.getDefaultVibrator();
        } else {
            vibrator = (Vibrator) context.getSystemService(Context.VIBRATOR_SERVICE);
        }
        if (vibrator == null || !vibrator.hasVibrator()) return NO_VIBRATOR;
        if (timings.length == 0) vibrator.cancel();
        else vibrator.vibrate(VibrationEffect.createWaveform(timings, -1));
        return VIBRATED;
    }
}
