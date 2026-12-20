package dev.tarve;

import android.content.Context;

/**
 * The app's JavaScript with no activity and no window, for a plugin's background work (a
 * JobService, a receiver's goAsync): assets/tarve/app.js runs on QuickJS as it does at launch,
 * with {@code args} after it in {@code process.argv}, until {@code process.exit} or until nothing
 * is left to run. Call it off the main thread, once per process, in a process that runs no Tarve
 * activity (a service declared with {@code android:process}); end that process after it.
 */
public final class TarveHeadless {
  static {
    System.loadLibrary("tarve_native");
  }

  private TarveHeadless() {}

  /**
   * Blocks until the app's JavaScript ends and returns its exit code ({@code process.exit}, else
   * {@code process.exitCode}, else 0). Throws IllegalStateException when it cannot run here.
   */
  public static native int run(Context context, String[] args);

  /**
   * Asks the run to end, from any thread: the app's {@code process} emits {@code "SIGTERM"}, as a
   * service systemd stops gets it. A run that does not end on it is the caller's to end (end the
   * process).
   */
  public static native void stop();
}
