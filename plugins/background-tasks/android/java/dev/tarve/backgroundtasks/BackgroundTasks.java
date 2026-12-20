package dev.tarve.backgroundtasks;

import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.content.ComponentName;
import android.content.Context;
import android.os.PersistableBundle;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The plugin's JobScheduler side, called from its JavaScript through tarve_android_java_call:
 * each method takes the app's Context and a string and answers a string. A task is a job whose
 * extras keep it (the JSON the JavaScript side wrote); its job id is derived from the task id.
 */
public final class BackgroundTasks {
  static final String TASK = "tarve.task";
  static final String ID = "tarve.id";
  /** JobInfo.MIN_BACKOFF_MILLIS is 10 s; the JavaScript side documents 30 s. */
  private static final long BACKOFF_MILLIS = 30_000;

  private BackgroundTasks() {}

  /** A job id for the task: stable, and apart from ids the app's own jobs pick from small numbers. */
  static int jobId(String id) {
    return ("dev.tarve.backgroundtasks:" + id).hashCode() | 0x40000000;
  }

  /**
   * {"task": {...}, "delayMs": n}: schedules it, replacing the task of the same id; from the run
   * of that task, once the run has ended (BackgroundTaskService.afterRunOf).
   */
  public static String register(final Context context, String argument) throws JSONException {
    JSONObject request = new JSONObject(argument);
    JSONObject task = request.getJSONObject("task");
    final String id = task.getString("id");
    int jobId = jobId(id);
    final JobScheduler scheduler = context.getSystemService(JobScheduler.class);
    JobInfo existing = scheduler.getPendingJob(jobId);
    if (existing != null && !id.equals(existing.getExtras().getString(ID))) {
      throw new IllegalStateException("job id " + jobId + " of task " + id + " is taken by another job");
    }
    PersistableBundle extras = new PersistableBundle();
    extras.putString(ID, id);
    extras.putString(TASK, task.toString());
    JobInfo.Builder builder = new JobInfo.Builder(jobId, new ComponentName(context, BackgroundTaskService.class))
        .setPersisted(true)
        .setExtras(extras);
    if (task.has("intervalMs")) builder.setPeriodic(task.getLong("intervalMs"));
    else builder.setMinimumLatency(request.getLong("delayMs"));
    JSONObject constraints = task.getJSONObject("constraints");
    if (constraints.getBoolean("network")) builder.setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY);
    if (constraints.getBoolean("charging")) builder.setRequiresCharging(true);
    // An idle job takes no backoff policy (JobInfo.Builder.build throws): the system retries it at its next idle window.
    if (constraints.getBoolean("idle")) builder.setRequiresDeviceIdle(true);
    else builder.setBackoffCriteria(BACKOFF_MILLIS, JobInfo.BACKOFF_POLICY_EXPONENTIAL);
    final JobInfo job = builder.build();
    Runnable schedule = new Runnable() {
      @Override
      public void run() {
        locked(context, id, new Runnable() {
          @Override
          public void run() {
            setRetries(context, id, 0);
            if (scheduler.schedule(job) != JobScheduler.RESULT_SUCCESS) {
              throw new IllegalStateException("JobScheduler refused task " + id + " (too many jobs scheduled?)");
            }
          }
        });
      }
    };
    if (!BackgroundTaskService.afterRunOf(id, schedule)) schedule.run();
    return "";
  }

  /** "true" when a task of that id was scheduled; from the run of that task, removed once the run has ended. */
  public static String unregister(final Context context, final String id) {
    JobScheduler scheduler = context.getSystemService(JobScheduler.class);
    JobInfo existing = scheduler.getPendingJob(jobId(id));
    if (existing == null || !id.equals(existing.getExtras().getString(ID))) {
      setRetries(context, id, 0);
      return "false";
    }
    Runnable remove = new Runnable() {
      @Override
      public void run() {
        locked(context, id, new Runnable() {
          @Override
          public void run() {
            cancel(context, id);
          }
        });
      }
    };
    if (!BackgroundTaskService.afterRunOf(id, remove)) remove.run();
    return "true";
  }

  static void cancel(Context context, String id) {
    setRetries(context, id, 0);
    context.getSystemService(JobScheduler.class).cancel(jobId(id));
  }

  /** The task's job is still the registration `generation` (a run's): the app has not replaced or removed it. */
  static boolean isRegistration(Context context, String id, String generation) {
    JobInfo job = context.getSystemService(JobScheduler.class).getPendingJob(jobId(id));
    if (job == null || !id.equals(job.getExtras().getString(ID))) return false;
    try {
      return new JSONObject(job.getExtras().getString(TASK)).getString("generation").equals(generation);
    } catch (JSONException e) {
      return false;
    }
  }

  /** A JSON array of the tasks, each a JSON string, with their retries so far. */
  public static String list(Context context, String unused) throws JSONException {
    JSONArray tasks = new JSONArray();
    for (JobInfo job : context.getSystemService(JobScheduler.class).getAllPendingJobs()) {
      String text = job.getExtras().getString(TASK);
      String id = job.getExtras().getString(ID);
      if (text == null || id == null || job.getId() != jobId(id)) continue;
      JSONObject task = new JSONObject(text);
      task.put("retries", retries(context, id));
      tasks.put(task.toString());
    }
    return tasks.toString();
  }

  // Retries asked for, per task: a file each, as the job's process and the app's both read them.
  private static File directory(Context context) {
    return new File(context.getNoBackupFilesDir(), "tarve-background-tasks");
  }

  private static File retriesFile(Context context, String id) {
    return new File(directory(context), id);
  }

  /**
   * Runs `body` holding task `id`'s lock, which the app's process and its jobs' process share:
   * what one checks of the task's registration, the other does not change before it has written.
   * Not reentrant: `body` takes no lock.
   */
  static void locked(Context context, String id, Runnable body) {
    File directory = directory(context);
    directory.mkdirs();
    // A FileLock is the process's: its threads take turns here first.
    synchronized (BackgroundTasks.class) {
      // Closing the file releases the lock.
      try (RandomAccessFile file = new RandomAccessFile(new File(directory, id + ".lock"), "rw")) {
        file.getChannel().lock();
        body.run();
      } catch (IOException e) {
        throw new IllegalStateException("cannot lock task " + id, e);
      }
    }
  }

  static int retries(Context context, String id) {
    try {
      return Integer.parseInt(new String(Files.readAllBytes(retriesFile(context, id).toPath()), StandardCharsets.UTF_8).trim());
    } catch (IOException | NumberFormatException e) {
      return 0;
    }
  }

  static void setRetries(Context context, String id, int retries) {
    File file = retriesFile(context, id);
    if (retries == 0) {
      file.delete();
      return;
    }
    File directory = file.getParentFile();
    directory.mkdirs();
    File temporary = new File(directory, id + "." + android.os.Process.myPid() + ".tmp");
    try (FileOutputStream out = new FileOutputStream(temporary)) {
      out.write(Integer.toString(retries).getBytes(StandardCharsets.UTF_8));
    } catch (IOException e) {
      throw new IllegalStateException("cannot record the retries of task " + id, e);
    }
    if (!temporary.renameTo(file)) throw new IllegalStateException("cannot record the retries of task " + id);
  }
}
