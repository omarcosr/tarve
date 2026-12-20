package dev.tarve.backgroundtasks;

import android.app.job.JobParameters;
import android.app.job.JobService;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.util.Log;
import dev.tarve.TarveHeadless;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Runs a task's job: the app's JavaScript with no window (TarveHeadless), launched with the
 * task's argument, whose exit code says retry (75) or done. It runs in a process of its own
 * (android:process in package.json tarve.android.application), one run per process: the process
 * ends after the run, and a job the system starts while it runs waits for a later one. A run
 * the system stops is asked to end (its signal aborts) and ended after a grace; one past its
 * budget (a handler that blocks the JavaScript) is ended as a retry.
 */
public final class BackgroundTaskService extends JobService {
  private static final String TAG = "tarve";
  private static final int RETRY = 75;
  /** What a run gets after a stop, or past its budget, before its process ends. */
  private static final long GRACE_MILLIS = 5_000;

  // This process's one run, from onStartJob until the process ends.
  private static JobParameters running;
  private static String runningId;
  private static String runningGeneration;
  private static boolean oneOff;
  /** The system stopped the job: it gets no jobFinished. */
  private static boolean stopped;
  private static boolean ended;
  /** Registrations the run's handler made for its own task, applied once the run has ended. */
  private static final List<Runnable> afterRun = new ArrayList<>();

  private final Handler main = new Handler(Looper.getMainLooper());

  /**
   * Holds `registration` of task `id` until this process's run of it has ended: JobScheduler
   * stops a running job that is scheduled again or cancelled. False when this process runs no such run.
   */
  static boolean afterRunOf(String id, Runnable registration) {
    synchronized (BackgroundTaskService.class) {
      if (running == null || ended || !id.equals(runningId)) return false;
      afterRun.add(registration);
      return true;
    }
  }

  @Override
  public boolean onStartJob(final JobParameters params) {
    synchronized (BackgroundTaskService.class) {
      if (running != null) {
        // This process has its one run: the job comes again in a fresh one, after the backoff.
        jobFinished(params, true);
        return true;
      }
      running = params;
    }
    final String argument;
    final long budget;
    try {
      JSONObject task = new JSONObject(params.getExtras().getString(BackgroundTasks.TASK));
      String id = task.getString("id");
      budget = task.getLong("budgetMs");
      int attempt = BackgroundTasks.retries(this, id) + 1;
      argument = "--tarve-background-task=id=" + id + "&handler=" + task.getString("handler")
          + "&attempt=" + attempt + "&budget=" + budget;
      synchronized (BackgroundTaskService.class) {
        runningId = id;
        runningGeneration = task.getString("generation");
        oneOff = !task.has("intervalMs");
      }
    } catch (JSONException | RuntimeException e) {
      Log.e(TAG, "background task job " + params.getJobId() + " has no task", e);
      end(false);
      return true;
    }
    final android.content.Context context = getApplicationContext();
    new Thread(new Runnable() {
      @Override
      public void run() {
        int code;
        try {
          code = TarveHeadless.run(context, new String[] {argument});
        } catch (Throwable e) {
          Log.e(TAG, "background task " + runningId + " could not run", e);
          code = 1;
        }
        end(code == RETRY);
      }
    }, "tarve-background-task").start();
    // The JavaScript ends the run at its budget, unless the handler keeps it from running.
    main.postDelayed(new Runnable() {
      @Override
      public void run() {
        Log.w(TAG, "background task " + runningId + " ran past its budget of " + budget + " ms: ended");
        end(true);
      }
    }, budget + GRACE_MILLIS);
    return true;
  }

  /** The system stops the job (its constraints no longer hold, or its time is up): it runs again later. */
  @Override
  public boolean onStopJob(JobParameters params) {
    synchronized (BackgroundTaskService.class) {
      if (running == null || ended || params.getJobId() != running.getJobId()) return false;
      stopped = true;
    }
    TarveHeadless.stop();
    main.postDelayed(new Runnable() {
      @Override
      public void run() {
        Log.w(TAG, "background task " + runningId + " did not end within " + GRACE_MILLIS + " ms of its stop: ended");
        end(true);
      }
    }, GRACE_MILLIS);
    return true;
  }

  /**
   * Ends the run, once: its retries recorded while its task is still the registration that ran,
   * jobFinished unless the system stopped the job (a stopped one-off that succeeded is then
   * cancelled), then the registrations its handler made, then the process. JobServiceEngine sends
   * jobFinished from the main looper, before the post below runs.
   */
  private void end(final boolean retry) {
    final JobParameters params;
    final String id;
    final String generation;
    final boolean wasStopped;
    final List<Runnable> registrations;
    synchronized (BackgroundTaskService.class) {
      if (ended) return;
      ended = true;
      params = running;
      id = runningId;
      generation = runningGeneration;
      wasStopped = stopped;
      registrations = new ArrayList<>(afterRun);
      afterRun.clear();
    }
    final android.content.Context context = this;
    try {
      // Under the task's lock: the app's process does not register or remove it in between.
      if (id != null) BackgroundTasks.locked(context, id, new Runnable() {
        @Override
        public void run() {
          if (!BackgroundTasks.isRegistration(context, id, generation)) return;
          BackgroundTasks.setRetries(context, id, retry ? BackgroundTasks.retries(context, id) + 1 : 0);
          if (wasStopped && !retry && oneOff) BackgroundTasks.cancel(context, id);
        }
      });
    } catch (RuntimeException e) {
      Log.e(TAG, "background task " + id + ": keeping its schedule failed", e);
    }
    if (!wasStopped) jobFinished(params, retry);
    main.post(new Runnable() {
      @Override
      public void run() {
        for (Runnable registration : registrations) {
          try {
            registration.run();
          } catch (RuntimeException e) {
            Log.e(TAG, "background task " + id + ": a registration its run made failed", e);
          }
        }
        Process.killProcess(Process.myPid());
      }
    });
  }
}
